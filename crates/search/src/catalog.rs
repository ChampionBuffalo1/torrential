//! Films and series from Cinemeta, the catalog Stremio uses, and from IMDb's suggestions, read
//! into the core catalog types. A search asks both, since IMDb finds what Cinemeta's search
//! misses, such as short films. Details come from Cinemeta.
//!
//! Details and pictures are kept under the cache folder, so a title page opens from disk and a
//! picture is fetched once. Picture addresses come only from Cinemeta's and IMDb's answers and
//! never leave this module: callers name a picture by title ID and kind.

mod anilist;
mod browse;
mod cinemeta;
mod wikidata;

pub use self::browse::{
    BrowseRequest, GENRES, OLDEST_YEAR, SERIES_OLDEST_YEAR, canonical_genre, current_year, genres, year_options,
};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use tokio::sync::Semaphore;
use tokio::time::Instant;
use torrential_core::metrics::{
    self, CacheKind, CacheOperation, CatalogAsset, CinemetaCatalog, CinemetaEndpoint, CinemetaOutcome, TitleArtKind,
    TitleArtOutcome, TitleByPersonDroppedReason, TitleByPersonOutcome, TitleDetailsCacheEvent,
    TitleLanguagesCacheEvent, TitleLanguagesOutcome, TitleSearchOutcome, TitleSearchProvider,
    TitleSearchProviderOutcome,
};
use torrential_core::title::normalized;
use torrential_core::{ArtKind, Error, ErrorCode, Kind, Language, TitleCard, TitleDetails, TitleId};
use url::{Host, Origin, Url};

use self::browse::CATALOG_CONCURRENCY;
use self::cinemeta::Described;
use crate::http::{BROWSER, FetchError, Http, endpoint};
use crate::imdb;
use crate::store::{self, Store};

const BASE: &str = "https://v3-cinemeta.strem.io/";
const ANILIST: &str = "https://graphql.anilist.co/";
/// A play waits this long at most for an anime's other names, and goes on without them.
const ALIASES_WITHIN: Duration = Duration::from_secs(3);
const LARGEST_ALIASES: usize = 256 << 10;
/// How long an anime's other names stay fresh, and how long it is before a title AniList does not
/// know is asked for again.
const ALIASES_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const NO_ALIASES_FOR: Duration = Duration::from_secs(24 * 60 * 60);
const ALIASES_BUDGET: u64 = 1 << 20;
/// The genre Cinemeta gives every anime. Only such a title is looked up on AniList.
const ANIMATION: &str = "Animation";
const WIKIDATA: &str = "https://www.wikidata.org/w/api.php";
/// Wikidata turns away a program that does not name itself and say where it is from.
const WIKIDATA_AGENT: &str =
    concat!("torrential/", env!("CARGO_PKG_VERSION"), " (https://github.com/nexxeln/torrential)");
const LARGEST_LANGUAGES: usize = 64 << 10;
/// How long a title's languages stay fresh, and how long it is before one Wikidata does not know
/// is asked for again.
const LANGUAGES_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const NO_LANGUAGES_FOR: Duration = Duration::from_secs(24 * 60 * 60);
const LANGUAGES_BUDGET: u64 = 1 << 20;
const LOOKUP_WITHIN: Duration = Duration::from_secs(8);
const LARGEST_LISTING: usize = 1 << 20;
/// A long-running series lists thousands of episodes.
const LARGEST_DETAILS: usize = 8 << 20;
const LARGEST_PICTURE: usize = 5 << 20;
const PICTURES_BUDGET: u64 = 256 << 20;
/// What the kept details of titles may take, four times the largest a title may have. Past it the
/// oldest go first.
const DETAILS_BUDGET: u64 = 32 << 20;
const MISS_FOR: Duration = Duration::from_secs(24 * 60 * 60);
const REDIRECTS: usize = 5;
/// The hosts the catalogs' pictures are on: Cinemeta's under metahub.space, IMDb's under
/// media-amazon.com, image.tmdb.org, where Cinemeta's episode pictures redirect, and YouTube's
/// trailer stills under ytimg.com. A host matches an entry that it is or ends with after a dot.
const PICTURE_HOSTS: &[&str] = &["metahub.space", "media-amazon.com", "image.tmdb.org", "ytimg.com"];
/// The hosts the catalog listings may be fetched from, besides the mirror.
const CATALOG_HOSTS: &[&str] = &["v3-cinemeta.strem.io", "cinemeta-catalogs.strem.io"];
/// Titles remembered from searches. Past this many the memory starts over.
const LISTED_MOST: usize = 4096;

/// How long a title's details stay fresh: a film rarely changes, and a series gains episodes.
fn fresh_for(kind: Kind) -> Duration {
    match kind {
        Kind::Film => Duration::from_secs(30 * 24 * 60 * 60),
        Kind::Series => Duration::from_secs(24 * 60 * 60),
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CatalogConfig {
    /// False keeps every lookup and every picture fetch off the network.
    pub online: bool,
    /// A Cinemeta mirror. `None` is https://v3-cinemeta.strem.io.
    pub endpoint: Option<String>,
    /// Where IMDb's suggestions are asked for. `None` is https://v3.sg.media-imdb.com.
    pub imdb_endpoint: Option<String>,
    /// Where AniList is asked for an anime's other names. `None` is https://graphql.anilist.co.
    pub anilist_endpoint: Option<String>,
    /// Where Wikidata is asked for a title's languages. `None` is
    /// https://www.wikidata.org/w/api.php.
    pub wikidata_endpoint: Option<String>,
    /// Where details and pictures are kept. `None` keeps them in memory.
    pub cache_dir: Option<PathBuf>,
}

impl Default for CatalogConfig {
    fn default() -> Self {
        Self {
            online: true,
            endpoint: None,
            imdb_endpoint: None,
            anilist_endpoint: None,
            wikidata_endpoint: None,
            cache_dir: None,
        }
    }
}

/// A picture of a title, as bytes a browser shows.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Picture {
    pub bytes: Arc<Vec<u8>>,
    pub format: ImageFormat,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImageFormat {
    Jpeg,
    Png,
    Webp,
}

impl ImageFormat {
    /// The format `bytes` start like. `None` for anything that is not a JPEG, PNG, or WebP picture.
    pub fn of(bytes: &[u8]) -> Option<ImageFormat> {
        match bytes {
            [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
            [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some(ImageFormat::Png),
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(ImageFormat::Webp),
            _ => None,
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Png => "image/png",
            ImageFormat::Webp => "image/webp",
        }
    }
}

/// Why a title has no picture of a kind. Each is remembered for a day.
enum Lack {
    Unnamed,
    Status(u16),
    Elsewhere,
    NotImage,
    TooLarge,
}

impl Lack {
    fn error(self, id: &TitleId, kind: ArtKind) -> Error {
        let what = match kind {
            ArtKind::Poster => "poster".to_string(),
            ArtKind::Background => "background".to_string(),
            ArtKind::Logo => "logo".to_string(),
            ArtKind::Trailer => "trailer still".to_string(),
            ArtKind::Thumbnail(e) => format!("season {} episode {} picture", e.season, e.episode),
        };
        let message = match self {
            Lack::Unnamed => format!("Cinemeta names no {what} for {id}"),
            Lack::Status(status) => format!("the {what} for {id} is gone: HTTP {status}"),
            Lack::Elsewhere => format!("the {what} for {id} is on a host pictures are not fetched from"),
            Lack::NotImage => format!("the {what} for {id} is not a JPEG, PNG, or WebP picture"),
            Lack::TooLarge => format!("the {what} for {id} is larger than {} MiB", LARGEST_PICTURE >> 20),
        };
        Error::new(ErrorCode::NotFound, message)
    }
}

/// One title of a search answer, with the poster address the search named.
pub(crate) struct Listed {
    pub card: TitleCard,
    pub poster: Option<Url>,
}

/// Cinemeta and IMDb's suggestions, behind the core catalog types.
pub struct Catalog {
    http: Http,
    /// Follows only redirects to an address a picture may come from.
    pictures: Http,
    picture_from: Allowed,
    /// Follows only redirects to a catalog host, with public DNS only.
    catalog_http: Http,
    catalog_from: Allowed,
    cinemeta: Url,
    imdb: Url,
    anilist: Url,
    wikidata: Url,
    /// Names the program, as Wikidata asks.
    named: Http,
    online: bool,
    store: Arc<Store>,
    /// The kind and picture addresses of each title recent searches or listings named.
    listed: Mutex<HashMap<TitleId, Remembered>>,
    catalog_permits: Arc<Semaphore>,
    catalog_cache: Arc<Mutex<browse::PageCache>>,
}

#[derive(Clone)]
struct Remembered {
    kind: Kind,
    poster: Option<Url>,
    background: Option<Url>,
}

/// Where a picture or catalog listing may be fetched from. Each redirect is checked again.
#[derive(Clone)]
struct Allowed {
    /// Exact host names allowed over HTTPS on port 443.
    hosts: &'static [&'static str],
    /// Domain suffixes whose hosts and subdomains are allowed over HTTPS on port 443.
    domains: &'static [&'static str],
    /// The host of a Cinemeta mirror the person set in config.yaml.
    mirror: Option<String>,
    /// A plain HTTP loopback origin, for tests against a local server.
    plain: Option<Origin>,
}

impl Allowed {
    fn allows(&self, url: &Url) -> bool {
        if self.plain.as_ref().is_some_and(|origin| url.origin() == *origin) {
            return true;
        }
        if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
            return false;
        }
        let Some(Host::Domain(host)) = url.host() else { return false };
        let listed = self.hosts.contains(&host)
            || self
                .domains
                .iter()
                .any(|known| host == *known || host.strip_suffix(known).is_some_and(|head| head.ends_with('.')));
        listed || self.mirror.as_deref() == Some(host)
    }

    /// A client that connects only to public addresses and follows only redirects to allowed
    /// addresses. A redirect elsewhere stops before that address is connected to.
    fn client(&self) -> Result<Http, Error> {
        let from = self.clone();
        let policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= REDIRECTS {
                attempt.error("too many redirects")
            } else if from.allows(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        });
        Http::public(BROWSER, policy).map_err(no_client)
    }
}

impl Catalog {
    /// Fails with `usage` when an endpoint is not a URL.
    pub fn new(config: &CatalogConfig) -> Result<Catalog, Error> {
        let cinemeta = endpoint(config.endpoint.as_deref().unwrap_or(BASE), "catalog")?;
        let mirror = match cinemeta.host() {
            Some(Host::Domain(host)) if config.endpoint.is_some() => Some(host.to_string()),
            _ => None,
        };
        let picture_from = Allowed { hosts: &[], domains: PICTURE_HOSTS, mirror: mirror.clone(), plain: None };
        let catalog_from = Allowed { hosts: CATALOG_HOSTS, domains: &[], mirror, plain: None };
        Ok(Catalog {
            http: Http::named(BROWSER).map_err(no_client)?,
            pictures: picture_from.client()?,
            picture_from,
            catalog_http: catalog_from.client()?,
            catalog_from,
            cinemeta,
            imdb: endpoint(config.imdb_endpoint.as_deref().unwrap_or(imdb::BASE), "IMDb")?,
            anilist: Url::parse(config.anilist_endpoint.as_deref().unwrap_or(ANILIST))
                .map_err(|e| Error::new(ErrorCode::Usage, format!("the AniList endpoint is not a URL: {e}")))?,
            wikidata: Url::parse(config.wikidata_endpoint.as_deref().unwrap_or(WIKIDATA))
                .map_err(|e| Error::new(ErrorCode::Usage, format!("the Wikidata endpoint is not a URL: {e}")))?,
            named: Http::named(WIKIDATA_AGENT).map_err(no_client)?,
            online: config.online,
            store: Arc::new(Store::new(config.cache_dir.clone())),
            listed: Mutex::default(),
            catalog_permits: Arc::new(Semaphore::new(browse::CATALOG_CONCURRENCY)),
            catalog_cache: Arc::new(Mutex::new(browse::PageCache::default())),
        })
    }

    /// Lets pictures also come over plain HTTP from `origin`, which must be a loopback address
    /// such as a test's local server.
    #[doc(hidden)]
    pub fn allow_plain_http_from(mut self, origin: &str) -> Result<Catalog, Error> {
        let loopback = |url: &Url| match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        let url = Url::parse(origin).ok().filter(|url| url.scheme() == "http" && loopback(url));
        let url =
            url.ok_or_else(|| Error::new(ErrorCode::Usage, format!("{origin} is not a loopback HTTP address")))?;
        self.picture_from.plain = Some(url.origin());
        self.catalog_from.plain = Some(url.origin());
        self.pictures = self.picture_from.client()?;
        self.catalog_http = self.catalog_from.client()?;
        Ok(self)
    }

    /// False when title lookups are off, and the catalog answers only from what it keeps.
    pub fn online(&self) -> bool {
        self.online
    }

    /// Films and series named like `words`: the films and series IMDb suggests, in IMDb's order,
    /// then those Cinemeta lists that IMDb did not. Of Cinemeta's, titles whose normalized name is
    /// the words come first, then the rest, each group in Cinemeta's order with films and series
    /// in turn. When any title's name holds every word, only those are listed. Answers when IMDb
    /// or either of Cinemeta's listings does. Empty when turned off.
    pub async fn search(&self, words: &str) -> Result<Vec<TitleCard>, Error> {
        let started = Instant::now();
        if !self.online || words.trim().is_empty() {
            metrics::title_search_duration(TitleSearchOutcome::Empty, started.elapsed().as_secs_f64());
            return Ok(Vec::new());
        }
        let deadline = Instant::now() + LOOKUP_WITHIN;
        let (suggested, films, series) = tokio::join!(
            self.suggested(words, deadline),
            self.listing(Kind::Film, words, deadline),
            self.listing(Kind::Series, words, deadline)
        );
        let failed_count = [suggested.is_err(), films.is_err(), series.is_err()].into_iter().filter(|f| *f).count();
        if let (Err(e), Err(_), Err(_)) = (&suggested, &films, &series) {
            metrics::title_search_duration(TitleSearchOutcome::Failed, started.elapsed().as_secs_f64());
            return Err(failed("search IMDb or Cinemeta", e.clone()));
        }
        let listed = ranked(words, films.unwrap_or_default(), series.unwrap_or_default());
        let cards = self.remember(holding(words, merged(suggested.unwrap_or_default(), listed)));
        let outcome = if failed_count > 0 {
            TitleSearchOutcome::Partial
        } else if cards.is_empty() {
            TitleSearchOutcome::Empty
        } else {
            TitleSearchOutcome::Ok
        };
        metrics::title_search_duration(outcome, started.elapsed().as_secs_f64());
        Ok(cards)
    }

    /// The titles of `card`'s kind under its normalized name, `card` among them, in the order a
    /// search lists them, IMDb's first. Whoever plays `card` tells from this whether another title
    /// shares its name and which one is listed first. `card`'s own row has IMDb's year, or none when
    /// IMDb does not list it. Empty when turned off.
    pub async fn namesakes(&self, card: &TitleCard) -> Result<Vec<TitleCard>, Error> {
        let started = Instant::now();
        if !self.online {
            metrics::title_search_duration(TitleSearchOutcome::Empty, started.elapsed().as_secs_f64());
            return Ok(Vec::new());
        }
        let deadline = Instant::now() + LOOKUP_WITHIN;
        let (suggested, listed) =
            tokio::join!(self.suggested(&card.name, deadline), self.listing(card.kind, &card.name, deadline));
        let partial = suggested.is_err() || listed.is_err();
        if let (Err(e), Err(_)) = (&suggested, &listed) {
            metrics::title_search_duration(TitleSearchOutcome::Failed, started.elapsed().as_secs_f64());
            return Err(failed("search IMDb or Cinemeta", e.clone()));
        }
        let name = normalized(&card.name);
        let suggested = suggested.unwrap_or_default();
        let on_imdb = suggested.iter().any(|listed| listed.card.id == card.id);
        let titles = self.remember(merged(suggested, listed.unwrap_or_default()));
        let mut cards: Vec<TitleCard> =
            titles.into_iter().filter(|other| other.kind == card.kind && normalized(&other.name) == name).collect();
        if let Some(own) = cards.iter_mut().find(|other| other.id == card.id && !on_imdb) {
            own.year = None;
        }
        let outcome = if partial {
            TitleSearchOutcome::Partial
        } else if cards.is_empty() {
            TitleSearchOutcome::Empty
        } else {
            TitleSearchOutcome::Ok
        };
        metrics::title_search_duration(outcome, started.elapsed().as_secs_f64());
        Ok(cards)
    }

    /// The series `name` is credited on as a writer or director, other than `not`, at most ten, in
    /// Cinemeta's order. Shorts are left out, and fewer than three are not listed. Empty when
    /// turned off.
    pub async fn by_person(&self, name: &str, not: &TitleId) -> Result<Vec<TitleCard>, Error> {
        let started = Instant::now();
        let name = name.trim();
        if !self.online || name.is_empty() {
            metrics::title_by_person_duration(TitleByPersonOutcome::Empty, started.elapsed().as_secs_f64());
            return Ok(Vec::new());
        }
        let deadline = Instant::now() + LOOKUP_WITHIN;
        let hits = match self.listing(Kind::Series, name, deadline).await {
            Ok(hits) => hits,
            Err(error) => {
                metrics::title_by_person_duration(TitleByPersonOutcome::Failed, started.elapsed().as_secs_f64());
                return Err(failed("search Cinemeta", error));
            }
        };
        let mut candidates = Vec::new();
        let mut seen = HashSet::new();
        for listed in hits {
            if listed.card.id == *not {
                metrics::title_by_person_dropped(TitleByPersonDroppedReason::SelfTitle);
            } else if seen.insert(listed.card.id.clone()) {
                candidates.push(listed.card.id);
            }
        }
        let loaded = stream::iter(candidates.into_iter().map(|id| async move {
            match self.kept_title(&id).await {
                Some(details) => Some(details),
                None => match tokio::time::timeout_at(deadline, self.title(&id)).await {
                    Ok(Ok(details)) => Some(details),
                    Ok(Err(_)) | Err(_) => None,
                },
            }
        }))
        .buffered(CATALOG_CONCURRENCY)
        .collect::<Vec<_>>()
        .await;
        let mut partial = false;
        let mut kept = Vec::new();
        for details in loaded {
            let Some(details) = details else {
                partial = true;
                metrics::title_by_person_dropped(TitleByPersonDroppedReason::LoadFailed);
                continue;
            };
            if !details.writers.iter().any(|writer| writer == name)
                && !details.directors.iter().any(|director| director == name)
            {
                metrics::title_by_person_dropped(TitleByPersonDroppedReason::NotCredited);
            } else if details.genres.iter().any(|genre| genre == "Short") {
                metrics::title_by_person_dropped(TitleByPersonDroppedReason::Short);
            } else {
                kept.push(details.card);
            }
        }
        kept.truncate(10);
        if kept.len() < 3 {
            kept.clear();
        }
        let outcome = if partial {
            TitleByPersonOutcome::Partial
        } else if kept.is_empty() {
            TitleByPersonOutcome::Empty
        } else {
            TitleByPersonOutcome::Ok
        };
        metrics::title_by_person_duration(outcome, started.elapsed().as_secs_f64());
        Ok(kept)
    }

    /// The other names the releases of the anime `details` describes go by, as AniList has them:
    /// its romaji and English titles, such as `Sousou no Frieren`, less its own name. `None` for
    /// a title that is not animation, one AniList does not know, and whenever AniList does not
    /// answer in 3 seconds, so a play never fails or waits long for them. Kept for 30 days, and a
    /// title AniList does not know is asked for again after a day. Turned off, only what is kept
    /// answers.
    pub async fn anime(&self, details: &TitleDetails) -> Option<Vec<String>> {
        if !details.genres.iter().any(|genre| genre == ANIMATION) {
            return None;
        }
        let name = format!("{}/{}.json", store::ALIASES, details.card.id);
        let kept = self.store.get(&name).await;
        let read = |kept: &store::Kept| serde_json::from_slice::<Option<Vec<String>>>(&kept.bytes).ok();
        if let Some(kept) = &kept
            && let Some(names) = read(kept)
            && kept.age() < if names.is_some() { ALIASES_FOR } else { NO_ALIASES_FOR }
        {
            return names;
        }
        let stale = || kept.as_ref().and_then(read).flatten();
        if !self.online {
            return stale();
        }
        let question = anilist::question(&details.card.name);
        let deadline = Instant::now() + ALIASES_WITHIN;
        let Ok(body) = self.http.post_json(&self.anilist, question, LARGEST_ALIASES, deadline).await else {
            return stale();
        };
        let Ok(names) = anilist::aliases(&body, &details.card) else { return stale() };
        if let Ok(bytes) = serde_json::to_vec(&names) {
            self.store.put(&name, &bytes).await;
            self.store.trim(store::ALIASES, ALIASES_BUDGET).await;
        }
        names
    }

    /// The languages the title `details` describes was made in, as Wikidata has them. Waits at most
    /// `within`, so a play never fails or waits long for them. Of a title in English and other
    /// languages it is English when the title is from an English-speaking country, and the others
    /// when it is not. When Wikidata does not know or answer, a title from an English-speaking
    /// country is in English, and any other's languages are empty. Kept for 30 days, and a title
    /// Wikidata does not know is asked for again after a day. Turned off, only what is kept
    /// answers.
    pub async fn languages(&self, details: &TitleDetails, within: Duration) -> Vec<Language> {
        let english = !details.countries.is_empty();
        let known = self.known_languages(&details.card.id, within).await;
        match known.iter().find(|language| language.is_english()) {
            Some(spoken) if english || known.len() == 1 => vec![*spoken],
            Some(_) => known.into_iter().filter(|language| !language.is_english()).collect(),
            None if known.is_empty() && english => Language::from_locale("en").into_iter().collect(),
            None => known,
        }
    }

    async fn known_languages(&self, id: &TitleId, within: Duration) -> Vec<Language> {
        let name = format!("{}/{id}.json", store::LANGUAGES);
        let kept = self.store.get(&name).await;
        let read = kept.as_ref().and_then(|kept| serde_json::from_slice::<Vec<Language>>(&kept.bytes).ok());
        if let (Some(kept), Some(languages)) = (&kept, &read)
            && kept.age() < if languages.is_empty() { NO_LANGUAGES_FOR } else { LANGUAGES_FOR }
        {
            metrics::title_languages_cache(TitleLanguagesCacheEvent::Hit);
            return languages.clone();
        }
        let had = read.is_some();
        let stale = read.unwrap_or_default();
        let unanswered = if had { TitleLanguagesCacheEvent::Stale } else { TitleLanguagesCacheEvent::Miss };
        if !self.online {
            metrics::title_languages_cache(unanswered);
            return stale;
        }
        let started = Instant::now();
        let answer = self.ask_languages(id, started + within).await;
        let outcome = match &answer {
            Ok(languages) if languages.is_empty() => TitleLanguagesOutcome::Empty,
            Ok(_) => TitleLanguagesOutcome::Ok,
            Err(outcome) => *outcome,
        };
        metrics::title_languages_duration(outcome, started.elapsed().as_secs_f64());
        let Ok(languages) = answer else {
            metrics::title_languages_cache(unanswered);
            return stale;
        };
        metrics::title_languages_cache(TitleLanguagesCacheEvent::Miss);
        if let Ok(bytes) = serde_json::to_vec(&languages) {
            self.store.put(&name, &bytes).await;
            self.store.trim(store::LANGUAGES, LANGUAGES_BUDGET).await;
        }
        languages
    }

    /// Fails when Wikidata does not answer by `deadline`, or not in a form this reads.
    async fn ask_languages(&self, id: &TitleId, deadline: Instant) -> Result<Vec<Language>, TitleLanguagesOutcome> {
        let ask = async |question: &[(&str, String)]| {
            let mut url = self.wikidata.clone();
            url.query_pairs_mut().extend_pairs(question);
            self.named.get(&url, LARGEST_LANGUAGES, deadline).await.map_err(|_| TitleLanguagesOutcome::Failed)
        };
        let found = wikidata::item(&ask(&wikidata::item_question(id)).await?);
        let Some(item) = found.map_err(|_| TitleLanguagesOutcome::Malformed)? else { return Ok(Vec::new()) };
        let languages = wikidata::languages(&ask(&wikidata::languages_question(&item)).await?);
        languages.map_err(|_| TitleLanguagesOutcome::Malformed)
    }

    /// From disk while fresh, a film for 30 days and a series for 1 day. A stale copy answers
    /// when Cinemeta does not. Turned off, only a kept copy answers.
    pub async fn title(&self, id: &TitleId) -> Result<TitleDetails, Error> {
        Ok(self.described(id).await?.details)
    }

    /// The copy of a title's details kept on this machine, however old, without asking Cinemeta.
    pub async fn kept_title(&self, id: &TitleId) -> Option<TitleDetails> {
        Some(self.kept(id).await?.1.details)
    }

    /// A picture Cinemeta named for this title, fetched once and kept. Only from an `https`
    /// address on a host the catalogs keep pictures on, at most 5 MiB, and only bytes that start
    /// like JPEG, PNG, or WebP.
    pub async fn art(&self, id: &TitleId, kind: ArtKind) -> Result<Picture, Error> {
        let mut outcome = TitleArtOutcome::FetchFailed;
        let result = self.art_picture(id, kind, &mut outcome).await;
        metrics::title_art_request(art_kind(kind), outcome);
        result
    }

    async fn art_picture(&self, id: &TitleId, kind: ArtKind, outcome: &mut TitleArtOutcome) -> Result<Picture, Error> {
        let kept = if kind == ArtKind::Trailer { self.kept(id).await } else { None };
        let mut name = picture_name(id, kind, kept.as_ref().and_then(|(_, described)| described.pictures.trailer_id()));
        if let Some(picture) = self.cached_picture(&name, outcome).await? {
            return Ok(picture);
        }
        if !self.online {
            *outcome = TitleArtOutcome::MissOffline;
            return Err(turned_off(&format!("the picture for {id} is not kept on this machine")));
        }
        let remembered = self.remembered_address(id, kind).is_some();
        let (address, trailer, fallback): (Result<Option<Url>, Error>, Option<String>, Option<Url>) =
            if kind == ArtKind::Trailer {
                let described = match kept {
                    Some((_, described)) => Ok(described),
                    None => self.described_from(id, None).await,
                };
                match described {
                    Ok(described) => (
                        Ok(described.pictures.address(kind).cloned()),
                        described.pictures.trailer_id().map(str::to_owned),
                        described.pictures.trailer_fallback().cloned(),
                    ),
                    Err(error) => (Err(error), None, None),
                }
            } else {
                (self.picture_address(id, kind).await, None, None)
            };
        let address = match address {
            Ok(Some(url)) => {
                if let Some(trailer) = trailer {
                    let named = picture_name(id, kind, Some(&trailer));
                    if named != name {
                        name = named;
                        if let Some(picture) = self.cached_picture(&name, outcome).await? {
                            return Ok(picture);
                        }
                    }
                }
                Ok(Some(url))
            }
            other => other,
        };
        let lack = match address {
            Ok(None) => Lack::Unnamed,
            Ok(Some(url)) => {
                let mut candidates = vec![url];
                if let Some(fallback) = fallback
                    && candidates.first().is_some_and(|first| *first != fallback)
                {
                    candidates.push(fallback);
                }
                let last = candidates.len() - 1;
                let mut lack = Lack::Unnamed;
                for (at, candidate) in candidates.into_iter().enumerate() {
                    if !self.picture_from.allows(&candidate) {
                        lack = Lack::Elsewhere;
                        continue;
                    }
                    match self.pictures.get(&candidate, LARGEST_PICTURE, Instant::now() + LOOKUP_WITHIN).await {
                        Ok(bytes) => match ImageFormat::of(&bytes) {
                            Some(format) => {
                                self.store.put(&name, &bytes).await;
                                let _ = self.store.trim(store::PICTURES, PICTURES_BUDGET).await;
                                *outcome =
                                    if remembered { TitleArtOutcome::Remembered } else { TitleArtOutcome::Fetched };
                                return Ok(Picture { bytes: Arc::new(bytes), format });
                            }
                            None => lack = Lack::NotImage,
                        },
                        Err(FetchError::TooLarge(_)) => lack = Lack::TooLarge,
                        Err(FetchError::Status(status)) if (300..400).contains(&status) => lack = Lack::Elsewhere,
                        Err(FetchError::Status(status)) if (400..500).contains(&status) => {
                            lack = Lack::Status(status);
                            if at < last {
                                continue;
                            }
                        }
                        Err(e) => {
                            *outcome = TitleArtOutcome::FetchFailed;
                            return Err(failed(&format!("fetch a picture for {id}"), e));
                        }
                    }
                    break;
                }
                lack
            }
            Err(error) => {
                *outcome = if error.code == ErrorCode::Usage {
                    TitleArtOutcome::MissNotConfigured
                } else {
                    TitleArtOutcome::FetchFailed
                };
                return Err(error);
            }
        };
        *outcome = match &lack {
            Lack::Unnamed => TitleArtOutcome::MissNoAddress,
            Lack::Elsewhere => TitleArtOutcome::MissBadHost,
            Lack::Status(_) => TitleArtOutcome::MissUpstreamStatus,
            Lack::NotImage => TitleArtOutcome::MissNotImage,
            Lack::TooLarge => TitleArtOutcome::MissTooLarge,
        };
        let error = lack.error(id, kind);
        let missed = format!("{name}.miss");
        self.store.put(&missed, error.message.as_bytes()).await;
        Err(error)
    }

    /// The picture kept under `name`, or the miss kept for it. `None` when neither answers.
    async fn cached_picture(&self, name: &str, outcome: &mut TitleArtOutcome) -> Result<Option<Picture>, Error> {
        if let Some(kept) = self.store.get(name).await {
            if let Some(format) = ImageFormat::of(&kept.bytes) {
                self.store.touch(name).await;
                *outcome = TitleArtOutcome::CacheHit;
                return Ok(Some(Picture { bytes: kept.bytes, format }));
            }
            metrics::cache_io_failure(CacheKind::Pictures, CacheOperation::DecodeCorrupt);
        }
        let missed = format!("{name}.miss");
        if let Some(miss) = self.store.get(&missed).await
            && miss.age() < MISS_FOR
        {
            *outcome = TitleArtOutcome::MissCached;
            return Err(Error::new(ErrorCode::NotFound, String::from_utf8_lossy(&miss.bytes)));
        }
        Ok(None)
    }

    /// IMDb's films and series for `words`, in its order.
    async fn suggested(&self, words: &str, deadline: Instant) -> Result<Vec<Listed>, FetchError> {
        let result = imdb::suggestions(&self.http, &self.imdb, &asked(words), deadline).await.map(imdb::listed);
        metrics::title_search_provider(TitleSearchProvider::Imdb, provider_outcome(&result));
        result
    }

    /// Cinemeta's titles of `kind` for `words`.
    async fn listing(&self, kind: Kind, words: &str, deadline: Instant) -> Result<Vec<Listed>, FetchError> {
        let started = Instant::now();
        let words = asked(words);
        let query = utf8_percent_encode(&words, NON_ALPHANUMERIC);
        let path = format!("catalog/{}/top/search={query}.json", cinemeta::segment(kind));
        let result: Result<Vec<Listed>, FetchError> = 'fetch: {
            let url = match self.cinemeta.join(&path) {
                Ok(url) => url,
                Err(error) => {
                    let error = FetchError::Connect(error.to_string());
                    metrics::cinemeta_request(
                        CinemetaEndpoint::Search,
                        CinemetaCatalog::None,
                        fetch_outcome(&error),
                        started.elapsed().as_secs_f64(),
                    );
                    break 'fetch Err(error);
                }
            };
            let body = match self.http.get(&url, LARGEST_LISTING, deadline).await {
                Ok(body) => body,
                Err(error) => {
                    metrics::cinemeta_request(
                        CinemetaEndpoint::Search,
                        CinemetaCatalog::None,
                        fetch_outcome(&error),
                        started.elapsed().as_secs_f64(),
                    );
                    break 'fetch Err(error);
                }
            };
            metrics::cinemeta_response_bytes(CinemetaEndpoint::Search, CinemetaCatalog::None, body.len());
            match cinemeta::listing(&body, kind) {
                Ok(listed) => {
                    metrics::cinemeta_request(
                        CinemetaEndpoint::Search,
                        CinemetaCatalog::None,
                        CinemetaOutcome::Ok,
                        started.elapsed().as_secs_f64(),
                    );
                    Ok(listed)
                }
                Err(error) => {
                    let error = FetchError::Decode(error.to_string());
                    metrics::cinemeta_request(
                        CinemetaEndpoint::Search,
                        CinemetaCatalog::None,
                        CinemetaOutcome::ParseError,
                        started.elapsed().as_secs_f64(),
                    );
                    Err(error)
                }
            }
        };
        let provider = match kind {
            Kind::Film => TitleSearchProvider::CinemetaMovie,
            Kind::Series => TitleSearchProvider::CinemetaSeries,
        };
        metrics::title_search_provider(provider, provider_outcome(&result));
        result
    }

    /// The cards of `listed`, remembering each title's kind and poster address so its details and
    /// poster need no second search.
    fn remember(&self, listed: Vec<Listed>) -> Vec<TitleCard> {
        let mut remembered = lock(&self.listed);
        if remembered.len() + listed.len() > LISTED_MOST {
            remembered.clear();
        }
        let cards = listed.into_iter().map(|Listed { card, poster }| {
            let entry = remembered.entry(card.id.clone()).or_insert(Remembered {
                kind: card.kind,
                poster: None,
                background: None,
            });
            entry.kind = card.kind;
            if poster.is_some() {
                entry.poster = poster;
            }
            card
        });
        cards.collect()
    }

    /// Remembers the kind, poster and background of rows a catalog listing returned, so picture
    /// requests resolve without a details fetch.
    fn remember_listings(&self, items: &[cinemeta::ListingItem]) {
        if items.is_empty() {
            return;
        }
        let mut remembered = lock(&self.listed);
        if remembered.len() + items.len() > LISTED_MOST {
            remembered.clear();
        }
        for item in items {
            let poster = cinemeta::metric_asset(item.poster.as_deref(), CatalogAsset::Poster);
            let background = cinemeta::metric_asset(item.background.as_deref(), CatalogAsset::Background);
            let entry = remembered.entry(item.card.id.clone()).or_insert(Remembered {
                kind: item.card.kind,
                poster: None,
                background: None,
            });
            entry.kind = item.card.kind;
            if let Some(poster) = poster {
                entry.poster = Some(poster);
            }
            if let Some(background) = background {
                entry.background = Some(background);
            }
        }
    }

    async fn described(&self, id: &TitleId) -> Result<Described, Error> {
        self.described_from(id, self.kept(id).await).await
    }

    /// `id`'s details, given the copy kept on disk when the caller already read it.
    async fn described_from(&self, id: &TitleId, kept: Option<(Duration, Described)>) -> Result<Described, Error> {
        let kept = match kept {
            Some((age, described)) if age < fresh_for(described.details.card.kind) => {
                metrics::title_details_cache(TitleDetailsCacheEvent::FreshHit);
                return Ok(described);
            }
            kept => kept,
        };
        if !self.online {
            return match kept {
                Some((_, described)) => {
                    metrics::title_details_cache(TitleDetailsCacheEvent::OfflineHit);
                    Ok(described)
                }
                None => {
                    metrics::title_details_cache(TitleDetailsCacheEvent::OfflineMiss);
                    Err(turned_off(&format!("{id} is not kept on this machine")))
                }
            };
        }
        let kept = kept.map(|(_, described)| described);
        if kept.is_none() {
            metrics::title_details_cache(TitleDetailsCacheEvent::Miss);
        }
        let kind =
            kept.as_ref().map(|d| d.details.card.kind).or_else(|| self.listed(id).map(|remembered| remembered.kind));
        match self.fetch_described(id, kind).await {
            Ok(Some((body, described))) => {
                self.keep_details(id, &body).await;
                Ok(described)
            }
            Ok(None) => match kept {
                Some(described) => {
                    metrics::title_details_cache(TitleDetailsCacheEvent::StaleHit);
                    Ok(described)
                }
                None => Err(Error::new(ErrorCode::NotFound, format!("Cinemeta has no film or series {id}"))),
            },
            Err(e) => match kept {
                Some(described) => {
                    metrics::title_details_cache(TitleDetailsCacheEvent::StaleHit);
                    Ok(described)
                }
                None => Err(failed(&format!("look up {id} on Cinemeta"), e)),
            },
        }
    }

    /// Keeps `id`'s details as Cinemeta answered them, and drops the oldest kept past the budget.
    async fn keep_details(&self, id: &TitleId, body: &[u8]) {
        self.store.put(&details_name(id), body).await;
        let _ = self.store.trim(store::TITLES, DETAILS_BUDGET).await;
    }

    /// The kept copy of a title's details and its age.
    async fn kept(&self, id: &TitleId) -> Option<(Duration, Described)> {
        let kept = self.store.get(&details_name(id)).await?;
        match cinemeta::described(&kept.bytes, id) {
            Ok(Some(described)) => Some((kept.age(), described)),
            _ => {
                metrics::cache_io_failure(CacheKind::Titles, CacheOperation::DecodeCorrupt);
                None
            }
        }
    }

    /// Asks Cinemeta for `id` as `kind`, or when the kind is not known as a series and then as a
    /// film. Asked first as a film, Cinemeta answers some series with another film's details.
    async fn fetch_described(
        &self,
        id: &TitleId,
        kind: Option<Kind>,
    ) -> Result<Option<(Vec<u8>, Described)>, FetchError> {
        let kinds = kind.map_or_else(|| vec![Kind::Series, Kind::Film], |kind| vec![kind]);
        let deadline = Instant::now() + LOOKUP_WITHIN;
        for kind in kinds {
            let started = Instant::now();
            let path = format!("meta/{}/{id}.json", cinemeta::segment(kind));
            let url = match self.cinemeta.join(&path) {
                Ok(url) => url,
                Err(error) => {
                    let error = FetchError::Connect(error.to_string());
                    metrics::cinemeta_request(
                        CinemetaEndpoint::Meta,
                        CinemetaCatalog::None,
                        fetch_outcome(&error),
                        started.elapsed().as_secs_f64(),
                    );
                    return Err(error);
                }
            };
            let body = match self.http.get(&url, LARGEST_DETAILS, deadline).await {
                Ok(body) => body,
                Err(FetchError::Status(404)) => {
                    metrics::cinemeta_request(
                        CinemetaEndpoint::Meta,
                        CinemetaCatalog::None,
                        CinemetaOutcome::HttpError,
                        started.elapsed().as_secs_f64(),
                    );
                    continue;
                }
                Err(error) => {
                    metrics::cinemeta_request(
                        CinemetaEndpoint::Meta,
                        CinemetaCatalog::None,
                        fetch_outcome(&error),
                        started.elapsed().as_secs_f64(),
                    );
                    return Err(error);
                }
            };
            metrics::cinemeta_response_bytes(CinemetaEndpoint::Meta, CinemetaCatalog::None, body.len());
            match cinemeta::described(&body, id) {
                Ok(Some(described)) => {
                    metrics::cinemeta_request(
                        CinemetaEndpoint::Meta,
                        CinemetaCatalog::None,
                        CinemetaOutcome::Ok,
                        started.elapsed().as_secs_f64(),
                    );
                    return Ok(Some((body, described)));
                }
                Ok(None) => {
                    metrics::cinemeta_request(
                        CinemetaEndpoint::Meta,
                        CinemetaCatalog::None,
                        CinemetaOutcome::Ok,
                        started.elapsed().as_secs_f64(),
                    );
                }
                Err(error) => {
                    let error = FetchError::Decode(error.to_string());
                    metrics::cinemeta_request(
                        CinemetaEndpoint::Meta,
                        CinemetaCatalog::None,
                        CinemetaOutcome::ParseError,
                        started.elapsed().as_secs_f64(),
                    );
                    return Err(error);
                }
            }
        }
        Ok(None)
    }

    /// Where Cinemeta says a picture is: a poster a search named, or else what the title's details
    /// name. A stale copy of the details names pictures well enough.
    pub async fn picture_address(&self, id: &TitleId, kind: ArtKind) -> Result<Option<Url>, Error> {
        if let Some(known) = self.remembered_address(id, kind) {
            return Ok(Some(known));
        }
        match self.kept(id).await {
            Some((_, described)) => Ok(described.pictures.address(kind).cloned()),
            None => Ok(self.described_from(id, None).await?.pictures.address(kind).cloned()),
        }
    }

    fn remembered_address(&self, id: &TitleId, kind: ArtKind) -> Option<Url> {
        let remembered = self.listed(id)?;
        match kind {
            ArtKind::Poster => remembered.poster,
            ArtKind::Background => remembered.background,
            _ => None,
        }
    }

    fn listed(&self, id: &TitleId) -> Option<Remembered> {
        lock(&self.listed).get(id).cloned()
    }
}

fn art_kind(kind: ArtKind) -> TitleArtKind {
    match kind {
        ArtKind::Poster => TitleArtKind::Poster,
        ArtKind::Background => TitleArtKind::Background,
        ArtKind::Logo => TitleArtKind::Logo,
        ArtKind::Trailer => TitleArtKind::Trailer,
        ArtKind::Thumbnail(_) => TitleArtKind::Thumbnail,
    }
}

/// The metric outcome of a failed Cinemeta request.
fn fetch_outcome(error: &FetchError) -> CinemetaOutcome {
    match error {
        FetchError::Timeout(_) => CinemetaOutcome::Timeout,
        FetchError::Status(status) if (300..400).contains(status) => CinemetaOutcome::RedirectRefused,
        FetchError::Status(_) => CinemetaOutcome::HttpError,
        FetchError::TooLarge(_) => CinemetaOutcome::TooLarge,
        FetchError::Decode(_) => CinemetaOutcome::ParseError,
        FetchError::Connect(reason) if reason.to_ascii_lowercase().contains("redirect") => {
            CinemetaOutcome::RedirectRefused
        }
        FetchError::Connect(_) => CinemetaOutcome::Network,
    }
}

fn provider_outcome(result: &Result<Vec<Listed>, FetchError>) -> TitleSearchProviderOutcome {
    match result {
        Ok(listed) if listed.is_empty() => TitleSearchProviderOutcome::Empty,
        Ok(_) => TitleSearchProviderOutcome::Ok,
        Err(FetchError::Timeout(_)) => TitleSearchProviderOutcome::Timeout,
        Err(FetchError::Status(_) | FetchError::TooLarge(_)) => TitleSearchProviderOutcome::Http,
        Err(FetchError::Connect(_)) => TitleSearchProviderOutcome::Connect,
        Err(FetchError::Decode(_)) => TitleSearchProviderOutcome::Decode,
    }
}

/// `words` as they are asked for: lowercase with single spaces, so the same words make the same
/// request.
fn asked(words: &str) -> String {
    words.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Titles whose normalized name is `words` first, then the rest. Each group keeps Cinemeta's
/// order, taking films and series in turn. A title listed twice stays where it first appears.
fn ranked(words: &str, films: Vec<Listed>, series: Vec<Listed>) -> Vec<Listed> {
    let wanted = normalized(words);
    let (mut films, mut series) = (films.into_iter(), series.into_iter());
    let turns = std::iter::from_fn(|| match (films.next(), series.next()) {
        (None, None) => None,
        (film, show) => Some(film.into_iter().chain(show)),
    });
    let mut seen = HashSet::new();
    let mut ranked: Vec<Listed> = turns.flatten().filter(|listed| seen.insert(listed.card.id.clone())).collect();
    ranked.sort_by_key(|listed| normalized(&listed.card.name) != wanted);
    ranked
}

/// The titles of `listed` whose names hold every word of `words`: a word of the name starts with
/// it, or it is the title's year. All of `listed` when none does, as for misspelled words, which
/// IMDb's suggestions still guess at.
fn holding(words: &str, listed: Vec<Listed>) -> Vec<Listed> {
    let words = normalized(words);
    let holds = |listed: &Listed| {
        let name = normalized(&listed.card.name);
        let year = listed.card.year.map(|year| year.to_string());
        words
            .split(' ')
            .all(|word| name.split(' ').any(|named| named.starts_with(word)) || year.as_deref() == Some(word))
    };
    if listed.iter().any(holds) { listed.into_iter().filter(holds).collect() } else { listed }
}

/// IMDb's titles in IMDb's order, then Cinemeta's others in Cinemeta's. A title both list keeps
/// IMDb's place and card, and Cinemeta's poster when IMDb names none.
fn merged(imdb: Vec<Listed>, mut cinemeta: Vec<Listed>) -> Vec<Listed> {
    let mut merged = Vec::with_capacity(imdb.len() + cinemeta.len());
    for mut listed in imdb {
        if let Some(at) = cinemeta.iter().position(|other| other.card.id == listed.card.id) {
            listed.poster = listed.poster.or(cinemeta.remove(at).poster);
        }
        merged.push(listed);
    }
    merged.extend(cinemeta);
    let mut seen = HashSet::new();
    merged.retain(|listed| seen.insert(listed.card.id.clone()));
    merged
}

fn details_name(id: &TitleId) -> String {
    format!("{}/{id}.json", store::TITLES)
}

fn picture_name(id: &TitleId, kind: ArtKind, trailer: Option<&str>) -> String {
    let kind = match kind {
        ArtKind::Poster => "poster".to_string(),
        ArtKind::Background => "background".to_string(),
        ArtKind::Logo => "logo".to_string(),
        ArtKind::Trailer => match trailer {
            Some(trailer) => format!("trailer-{trailer}"),
            None => "trailer".to_string(),
        },
        ArtKind::Thumbnail(e) => format!("s{}e{}", e.season, e.episode),
    };
    format!("{}/{id}.{kind}", store::PICTURES)
}

fn turned_off(why: &str) -> Error {
    Error::new(ErrorCode::Usage, format!("title lookups are off in config.yaml, and {why}"))
        .with_hint("turn title lookups on in config.yaml")
}

fn failed(what: &str, e: FetchError) -> Error {
    Error::new(ErrorCode::FetchFailed, format!("cannot {what}: {}", crate::fetch_reason(e)))
        .with_hint("try again in a moment")
}

fn no_client(e: reqwest::Error) -> Error {
    Error::internal(format!("cannot start the HTTP client for the catalog: {e}"))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(id: &str, kind: Kind, name: &str) -> Listed {
        Listed {
            card: TitleCard { id: id.parse().unwrap(), kind, name: name.into(), year: None, rating: None },
            poster: None,
        }
    }

    fn ids(listed: Vec<Listed>) -> Vec<String> {
        listed.into_iter().map(|listed| listed.card.id.to_string()).collect()
    }

    #[tokio::test]
    async fn kept_details_stay_within_their_budget_and_the_oldest_go_first() {
        let catalog = Catalog::new(&CatalogConfig { online: false, ..CatalogConfig::default() }).unwrap();
        let ids = ["tt0000001", "tt0000002", "tt0000003"].map(|id| id.parse::<TitleId>().unwrap());
        let large = vec![b' '; (DETAILS_BUDGET / 3 + 1) as usize];
        for id in &ids {
            catalog.keep_details(id, &large).await;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let mut kept = Vec::new();
        for id in &ids {
            kept.push(catalog.store.get(&details_name(id)).await.is_some());
        }
        assert_eq!(kept, [false, true, true]);
    }

    #[tokio::test]
    async fn a_picture_host_whose_name_leads_to_this_machine_is_never_connected_to() {
        let from = Allowed { hosts: &[], domains: PICTURE_HOSTS, mirror: Some("localhost".into()), plain: None };
        let url = Url::parse("https://localhost/poster.jpg").unwrap();
        assert!(from.allows(&url));
        let fetched = from.client().unwrap().get(&url, LARGEST_PICTURE, Instant::now() + LOOKUP_WITHIN).await;
        let Err(FetchError::Connect(why)) = fetched else { panic!("not refused: {fetched:?}") };
        assert!(why.contains("localhost has no address on the public internet"), "{why}");
    }

    #[test]
    fn a_title_whose_name_misses_a_word_is_left_out_unless_every_title_does() {
        let dated = |id, name, year| Listed {
            card: TitleCard { year: Some(year), ..listed(id, Kind::Film, name).card },
            poster: None,
        };
        let found = || {
            vec![
                listed("tt1727587", Kind::Film, "Sintel"),
                dated("tt0816692", "Interstellar", 2014),
                listed("tt1196946", Kind::Series, "The Mentalist"),
                dated("tt0063350", "Night of the Living Dead", 1968),
                dated("tt0100258", "Night of the Living Dead", 1990),
            ]
        };
        assert_eq!(ids(holding("sintel", found())), ["tt1727587"]);
        assert_eq!(ids(holding("SINT", found())), ["tt1727587"], "a word a name starts with, as it is typed");
        assert_eq!(ids(holding("night living 1968", found())), ["tt0063350"], "a year is the title's");
        assert_eq!(ids(holding("interstelar", found())).len(), 5, "a misspelling keeps the suggestions");
    }

    #[test]
    fn exact_names_come_first_and_each_group_takes_films_and_series_in_turn() {
        let films = vec![
            listed("tt0000001", Kind::Film, "Dune: Part Two"),
            listed("tt0000002", Kind::Film, "Dune"),
            listed("tt0000003", Kind::Film, "Dune World"),
            listed("tt0000004", Kind::Film, "DUNE"),
        ];
        let series = vec![listed("tt0000011", Kind::Series, "Dune"), listed("tt0000002", Kind::Film, "Dune")];
        assert_eq!(
            ids(ranked(" dune", films, series)),
            ["tt0000011", "tt0000002", "tt0000004", "tt0000001", "tt0000003"]
        );
    }

    #[test]
    fn imdbs_titles_lead_and_a_title_both_list_appears_once_with_imdbs_poster_first() {
        let poster = |listed: Listed, url: &str| Listed { poster: Some(Url::parse(url).unwrap()), ..listed };
        let imdb = vec![
            poster(listed("tt0000002", Kind::Film, "Dune"), "https://imdb/2"),
            listed("tt0000003", Kind::Film, "Dune World"),
            listed("tt0000002", Kind::Film, "Dune"),
        ];
        let cinemeta = vec![
            listed("tt0000001", Kind::Film, "Dune"),
            poster(listed("tt0000003", Kind::Film, "Dune World"), "https://cinemeta/3"),
            poster(listed("tt0000002", Kind::Film, "Dune"), "https://cinemeta/2"),
        ];
        let merged = merged(imdb, cinemeta);
        let posters: Vec<Option<&str>> = merged.iter().map(|listed| listed.poster.as_ref().map(Url::as_str)).collect();
        assert_eq!(posters, [Some("https://imdb/2"), Some("https://cinemeta/3"), None]);
        assert_eq!(ids(merged), ["tt0000002", "tt0000003", "tt0000001"]);
    }
}
