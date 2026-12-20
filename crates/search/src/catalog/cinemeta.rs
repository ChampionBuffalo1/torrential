//! Cinemeta's answers, read into the core catalog types. Nothing else sees its JSON.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use torrential_core::catalog::Episode;
use torrential_core::catalog::{Countries, Country, ShowStatus};
use torrential_core::metrics::{
    self, CatalogAsset, CatalogAssetOutcome, CinemetaKind, ListingAnomaly, ListingRowOutcome, TitleDetailsField,
    TitleDetailsFieldState, TitleDetailsKind, TitleDetailsParseOutcome,
};
use torrential_core::{Art, ArtKind, EpisodeInfo, Kind, Season, TitleCard, TitleDetails, TitleId};
use url::Url;

use super::Listed;
use crate::dates;

/// The path segment Cinemeta names a kind by.
pub fn segment(kind: Kind) -> &'static str {
    match kind {
        Kind::Film => "movie",
        Kind::Series => "series",
    }
}

fn kind(segment: &str) -> Option<Kind> {
    [Kind::Film, Kind::Series].into_iter().find(|kind| self::segment(*kind) == segment)
}

/// A title's details, with the address of each picture Cinemeta named for it.
pub struct Described {
    pub details: TitleDetails,
    pub pictures: Pictures,
}

#[derive(Default)]
pub struct Pictures {
    poster: Option<Url>,
    background: Option<Url>,
    logo: Option<Url>,
    thumbnails: HashMap<Episode, Url>,
}

impl Pictures {
    pub fn address(&self, kind: ArtKind) -> Option<&Url> {
        match kind {
            ArtKind::Poster => self.poster.as_ref(),
            ArtKind::Background => self.background.as_ref(),
            ArtKind::Logo => self.logo.as_ref(),
            ArtKind::Thumbnail(episode) => self.thumbnails.get(&episode),
        }
    }
}

/// A string or a number, as Cinemeta writes years and ratings either way.
#[derive(Deserialize)]
#[serde(untagged)]
enum Loose {
    Text(String),
    Number(serde_json::Number),
}

impl Loose {
    fn text(&self) -> String {
        match self {
            Loose::Text(text) => text.clone(),
            Loose::Number(number) => number.to_string(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listing {
    metas: Option<Vec<Value>>,
    has_more: Option<bool>,
}

/// One rich row of a Cinemeta listing, kept internal to the search crate.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub(crate) struct ListingItem {
    pub(crate) card: TitleCard,
    #[serde(default)]
    pub(crate) genres: Vec<String>,
    #[serde(default)]
    pub(crate) released: Option<i64>,
    #[serde(default)]
    pub(crate) runtime_min: Option<u32>,
    #[serde(default)]
    pub(crate) cast: Vec<String>,
    #[serde(default)]
    pub(crate) country_names: Vec<String>,
    #[serde(default)]
    pub(crate) description: Option<String>,
    #[serde(default)]
    pub(crate) popularity: Option<f64>,
    #[serde(default)]
    pub(crate) status: Option<ShowStatus>,
    #[serde(default)]
    pub(crate) poster: Option<String>,
    #[serde(default)]
    pub(crate) background: Option<String>,
}

/// A page this close to the 50-row source page size counts as full even when Cinemeta says
/// `hasMore` is false. Cinemeta's flag is unreliable on 49-row pages followed by more rows.
const NEAR_FULL_PAGE: usize = 40;

/// One source page of a Cinemeta catalog, kept internal to the search crate.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub(crate) struct ListingPage {
    #[serde(default)]
    pub(crate) items: Vec<ListingItem>,
    #[serde(default)]
    pub(crate) has_more: bool,
}

impl ListingPage {
    /// Whether more pages may follow. Pages cached before Cinemeta's `hasMore` was corrected still
    /// carry false on a near-full page, so the row count keeps the stream going.
    pub(crate) fn more_follows(&self) -> bool {
        self.has_more || self.items.len() >= NEAR_FULL_PAGE
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    id: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    name: Option<String>,
    release_info: Option<Loose>,
    year: Option<Loose>,
    imdb_rating: Option<Loose>,
    description: Option<String>,
    genres: Option<Value>,
    genre: Option<Value>,
    released: Option<String>,
    runtime: Option<Loose>,
    cast: Option<Value>,
    country: Option<Value>,
    popularity: Option<Loose>,
    status: Option<String>,
    director: Option<Value>,
    writer: Option<Value>,
    creator: Option<Value>,
    language: Option<Value>,
    awards: Option<String>,
    poster: Option<String>,
    background: Option<String>,
    logo: Option<String>,
    videos: Option<Vec<Value>>,
}

#[derive(Deserialize)]
struct Answer {
    meta: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Video {
    season: Option<u32>,
    episode: Option<u32>,
    number: Option<u32>,
    name: Option<String>,
    title: Option<String>,
    released: Option<String>,
    first_aired: Option<String>,
    overview: Option<String>,
    description: Option<String>,
    thumbnail: Option<String>,
}

impl Meta {
    /// The card for this title, when its ID is a title ID and it has a name.
    fn card(&self, kind: Kind) -> Option<TitleCard> {
        let name = self.name.as_deref().map(unescaped).filter(|name| !name.is_empty())?;
        let year = self.release_info.as_ref().or(self.year.as_ref()).and_then(|year| first_year(&year.text()));
        Some(TitleCard {
            id: self.id.parse().ok()?,
            kind,
            name,
            year,
            rating: self.imdb_rating.as_ref().and_then(|rating| rating_of(&rating.text())),
        })
    }

    fn genres(&self) -> Vec<String> {
        let genres = names(self.genres.clone());
        if genres.is_empty() { names(self.genre.clone()) } else { genres }
    }

    fn released_at(&self) -> Option<i64> {
        self.released.as_deref().and_then(dates::rfc3339)
    }

    fn country_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        match self.country.clone() {
            Some(Value::String(text)) => out.extend(text.split(',').map(unescaped)),
            Some(Value::Array(items)) => {
                for item in items {
                    if let Value::String(text) = item {
                        out.extend(text.split(',').map(unescaped));
                    }
                }
            }
            _ => {}
        }
        out.retain(|name| !name.is_empty());
        out
    }

    fn languages(&self) -> Vec<String> {
        names(self.language.clone())
            .into_iter()
            .flat_map(|entry| entry.split(',').map(unescaped).collect::<Vec<_>>())
            .filter(|language| !language.is_empty())
            .collect()
    }

    fn runtime_min(&self) -> Option<u32> {
        self.runtime.as_ref().and_then(|runtime| minutes(&runtime.text()))
    }

    fn popularity(&self) -> Option<f64> {
        let value = self.popularity.as_ref()?.text().parse::<f64>().ok()?;
        value.is_finite().then_some(value)
    }

    fn awards(&self) -> Option<String> {
        self.awards.as_deref().map(unescaped).filter(|awards| !awards.is_empty())
    }

    fn description(&self) -> Option<String> {
        self.description.as_deref().map(unescaped).filter(|text| !text.is_empty())
    }

    fn listing_item(&self, kind: Kind) -> Option<ListingItem> {
        Some(ListingItem {
            card: self.card(kind)?,
            genres: self.genres(),
            released: self.released_at(),
            runtime_min: self.runtime_min(),
            cast: names(self.cast.clone()),
            country_names: self.country_names(),
            description: self.description(),
            popularity: self.popularity(),
            status: status_of(self.status.as_deref()),
            poster: self.poster.clone(),
            background: self.background.clone(),
        })
    }
}

/// The rows and `hasMore` of a Cinemeta catalog page. A row without a title ID or a name is left out.
pub(crate) fn page(body: &[u8], kind: Kind) -> Result<ListingPage, serde_json::Error> {
    let listing: Listing = serde_json::from_slice(body)?;
    let metas = listing.metas.unwrap_or_default();
    let kind_metric = metric_kind(kind);
    let row_count = metas.len();
    let reported_more = match listing.has_more {
        Some(has_more) => has_more,
        None => {
            metrics::catalog_listing_anomaly(kind_metric, ListingAnomaly::HasMoreAbsent);
            metrics::catalog_listing_anomaly(kind_metric, ListingAnomaly::HasMoreInferred);
            row_count >= 50
        }
    };
    if reported_more && row_count == 0 {
        metrics::catalog_listing_anomaly(kind_metric, ListingAnomaly::EmptyWithHasMore);
    }
    if reported_more && (1..50).contains(&row_count) {
        metrics::catalog_listing_anomaly(kind_metric, ListingAnomaly::ShortHasMore);
    }
    if row_count > 50 {
        metrics::catalog_listing_anomaly(kind_metric, ListingAnomaly::Over50Rows);
    }
    let has_more = row_count > 0 && (reported_more || row_count >= NEAR_FULL_PAGE);
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for meta in metas {
        let meta = match Meta::deserialize(meta) {
            Ok(meta) => meta,
            Err(_) => {
                metrics::catalog_listing_row(kind_metric, ListingRowOutcome::DroppedDeserialize);
                continue;
            }
        };
        match meta.listing_item(kind) {
            Some(item) => {
                metrics::catalog_listing_row(kind_metric, ListingRowOutcome::Kept);
                if !seen.insert(item.card.id.clone()) {
                    metrics::catalog_listing_anomaly(kind_metric, ListingAnomaly::DuplicateId);
                }
                items.push(item);
            }
            None => metrics::catalog_listing_row(kind_metric, ListingRowOutcome::DroppedNoCard),
        }
    }
    Ok(ListingPage { items, has_more })
}

/// The titles of a search answer in Cinemeta's order. A title without a title ID or a name is left out.
pub fn listing(body: &[u8], kind: Kind) -> Result<Vec<Listed>, serde_json::Error> {
    let page = page(body, kind)?;
    let listed = page.items.into_iter().map(|item| Listed { card: item.card, poster: address(item.poster) });
    Ok(listed.collect())
}

/// The title `id` as a details answer describes it. `None` when the answer names no such title, as
/// Cinemeta's `{}` for a film asked for as a series, or a meta with no ID or no name for an unknown ID.
pub fn described(body: &[u8], id: &TitleId) -> Result<Option<Described>, serde_json::Error> {
    let answer = match serde_json::from_slice::<Answer>(body) {
        Ok(answer) => answer,
        Err(error) => {
            metrics::title_details_parse(TitleDetailsKind::Unknown, TitleDetailsParseOutcome::DeserializeDrop);
            return Err(error);
        }
    };
    let Some(meta_value) = answer.meta else {
        metrics::title_details_parse(TitleDetailsKind::Unknown, TitleDetailsParseOutcome::EmptyAnswer);
        return Ok(None);
    };
    let guessed = title_kind_of(&meta_value);
    let Some(mut meta) = Meta::deserialize(meta_value).ok() else {
        metrics::title_details_parse(guessed, TitleDetailsParseOutcome::DeserializeDrop);
        return Ok(None);
    };
    let Some(kind) = meta.kind.as_deref().and_then(kind) else {
        metrics::title_details_parse(guessed, TitleDetailsParseOutcome::MissingKind);
        return Ok(None);
    };
    let kind_metric = title_kind(kind);
    let Some(card) = meta.card(kind) else {
        metrics::title_details_parse(kind_metric, TitleDetailsParseOutcome::MissingCard);
        return Ok(None);
    };
    if card.id != *id {
        metrics::title_details_parse(kind_metric, TitleDetailsParseOutcome::IdMismatch);
        return Ok(None);
    }
    let videos = std::mem::take(&mut meta.videos).unwrap_or_default();
    let mut episodes = Vec::new();
    if kind == Kind::Series {
        for video in videos {
            let Ok(video) = Video::deserialize(video) else {
                metrics::title_details_parse(kind_metric, TitleDetailsParseOutcome::VideoDrop);
                continue;
            };
            match episode(video) {
                Some(episode) => episodes.push(episode),
                None => metrics::title_details_parse(kind_metric, TitleDetailsParseOutcome::VideoDrop),
            }
        }
    }
    let pictures = Pictures {
        poster: address(meta.poster.clone()),
        background: address(meta.background.clone()),
        logo: address(meta.logo.clone()),
        thumbnails: episodes.iter().filter_map(|(info, url)| Some((info.episode, url.clone()?))).collect(),
    };
    let country_names = meta.country_names();
    let details = TitleDetails {
        card,
        synopsis: meta.description(),
        genres: meta.genres(),
        runtime_min: meta.runtime_min(),
        cast: names(meta.cast.clone()),
        countries: listed_in(&country_names.join(", ")),
        art: Art {
            poster: pictures.poster.is_some(),
            background: pictures.background.is_some(),
            logo: pictures.logo.is_some(),
        },
        seasons: seasons(episodes.into_iter().map(|(info, _)| info)),
        released: meta.released_at(),
        languages: meta.languages(),
        country_names,
        status: status_of(meta.status.as_deref()),
        directors: names(meta.director.clone()),
        writers: names(meta.writer.clone()),
        creators: names(meta.creator.clone()),
        awards: meta.awards(),
    };
    let fields = [
        (TitleDetailsField::Released, details.released.is_some()),
        (TitleDetailsField::Languages, !details.languages.is_empty()),
        (TitleDetailsField::CountryNames, !details.country_names.is_empty()),
        (TitleDetailsField::Status, details.status.is_some()),
        (TitleDetailsField::Directors, !details.directors.is_empty()),
        (TitleDetailsField::Writers, !details.writers.is_empty()),
        (TitleDetailsField::Creators, !details.creators.is_empty()),
        (TitleDetailsField::Awards, details.awards.is_some()),
        (TitleDetailsField::RuntimeMin, details.runtime_min.is_some()),
        (TitleDetailsField::Genres, !details.genres.is_empty()),
        (TitleDetailsField::Cast, !details.cast.is_empty()),
        (TitleDetailsField::Countries, !details.countries.is_empty()),
        (TitleDetailsField::Synopsis, details.synopsis.is_some()),
        (TitleDetailsField::Rating, details.card.rating.is_some()),
        (TitleDetailsField::Poster, details.art.poster),
        (TitleDetailsField::Background, details.art.background),
        (TitleDetailsField::Logo, details.art.logo),
        (TitleDetailsField::Seasons, !details.seasons.is_empty()),
    ];
    for (field, present) in fields {
        let state = if present { TitleDetailsFieldState::Present } else { TitleDetailsFieldState::Missing };
        metrics::title_details_field(kind_metric, field, state);
    }
    metrics::title_details_parse(kind_metric, TitleDetailsParseOutcome::Ok);
    Ok(Some(Described { details, pictures }))
}

fn title_kind(kind: Kind) -> TitleDetailsKind {
    match kind {
        Kind::Film => TitleDetailsKind::Movie,
        Kind::Series => TitleDetailsKind::Series,
    }
}

fn title_kind_of(meta: &Value) -> TitleDetailsKind {
    match meta.get("type").and_then(Value::as_str) {
        Some("movie") => TitleDetailsKind::Movie,
        Some("series") => TitleDetailsKind::Series,
        _ => TitleDetailsKind::Unknown,
    }
}

pub(crate) fn metric_asset(text: Option<&str>, asset: CatalogAsset) -> Option<Url> {
    match text {
        None => {
            metrics::catalog_listing_asset(asset, CatalogAssetOutcome::Missing);
            None
        }
        Some(text) => match Url::parse(text.trim()) {
            Ok(url) => {
                metrics::catalog_listing_asset(asset, CatalogAssetOutcome::Present);
                Some(url)
            }
            Err(_) => {
                metrics::catalog_listing_asset(asset, CatalogAssetOutcome::Unparseable);
                None
            }
        },
    }
}

/// Maps a core kind to the bounded Cinemeta metric label.
pub(crate) fn metric_kind(kind: Kind) -> CinemetaKind {
    match kind {
        Kind::Film => CinemetaKind::Movie,
        Kind::Series => CinemetaKind::Series,
    }
}

fn episode(video: Video) -> Option<(EpisodeInfo, Option<Url>)> {
    let episode = Episode { season: video.season?, episode: video.episode.or(video.number)? };
    let text = |text: Option<String>| text.as_deref().map(unescaped).filter(|text| !text.is_empty());
    let thumbnail = address(video.thumbnail);
    let info = EpisodeInfo {
        episode,
        name: text(video.name.or(video.title)),
        aired: video.released.or(video.first_aired).as_deref().and_then(dates::rfc3339),
        overview: text(video.overview.or(video.description)),
        thumbnail: thumbnail.is_some(),
    };
    Some((info, thumbnail))
}

/// Seasons by number with specials last, and each season's episodes by number. The first of
/// two videos with the same season and number stays.
fn seasons(episodes: impl Iterator<Item = EpisodeInfo>) -> Vec<Season> {
    let mut by_season: BTreeMap<(bool, u32), BTreeMap<u32, EpisodeInfo>> = BTreeMap::new();
    for info in episodes {
        let Episode { season, episode } = info.episode;
        by_season.entry((season == 0, season)).or_default().entry(episode).or_insert(info);
    }
    let seasons = by_season
        .into_iter()
        .map(|((_, number), episodes)| Season { number, episodes: episodes.into_values().collect() });
    seasons.collect()
}

/// The names Cinemeta writes each country by.
const COUNTRY_NAMES: [(Country, &[&str]); 6] = [
    (Country::Us, &["United States", "United States of America", "USA"]),
    (Country::Uk, &["United Kingdom", "UK"]),
    (Country::Au, &["Australia"]),
    (Country::Ca, &["Canada"]),
    (Country::Nz, &["New Zealand"]),
    (Country::Ie, &["Ireland"]),
];

/// The countries Cinemeta lists as `United States, United Kingdom`. A country without a code in
/// `Country` is left out.
fn listed_in(text: &str) -> Countries {
    let named = |name: &str| {
        COUNTRY_NAMES.iter().find(|(_, names)| names.iter().any(|n| n.eq_ignore_ascii_case(name))).map(|row| row.0)
    };
    text.split(',').filter_map(|name| named(name.trim())).collect()
}

fn address(text: Option<String>) -> Option<Url> {
    Url::parse(text?.trim()).ok()
}

/// A list of names Cinemeta writes as an array or a single string.
fn names(value: Option<Value>) -> Vec<String> {
    let items: Vec<String> = match value {
        Some(Value::String(text)) => vec![unescaped(&text)],
        Some(Value::Array(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(unescaped(&text)),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    items.into_iter().filter(|name| !name.is_empty()).collect()
}

fn status_of(text: Option<&str>) -> Option<ShowStatus> {
    match text?.trim().to_ascii_lowercase().as_str() {
        "continuing" => Some(ShowStatus::Continuing),
        "ended" => Some(ShowStatus::Ended),
        _ => None,
    }
}

/// The year a `releaseInfo` such as `1968` or `2008–2013` starts with.
fn first_year(text: &str) -> Option<u16> {
    let digits: String = text.trim().chars().take_while(char::is_ascii_digit).collect();
    if digits.len() == 4 { digits.parse().ok() } else { None }
}

/// The minutes of a `runtime` such as `96 min`.
fn minutes(text: &str) -> Option<u32> {
    let text = text.trim();
    let digits = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let unit = text[digits..].trim_start();
    if unit.is_empty() || unit.starts_with("min") { text[..digits].parse().ok().filter(|&n| n > 0) } else { None }
}

fn rating_of(text: &str) -> Option<f32> {
    text.trim().parse().ok().filter(|rating| (0.0..=10.0).contains(rating))
}

/// `text` with its HTML character references decoded, as Cinemeta leaves them in names such as `O&apos;Dea`.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest[1..].find(';').filter(|&end| end <= 8).and_then(|end| {
            let reference = &rest[1..=end];
            let char = match reference {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                _ => {
                    let code = reference.strip_prefix('#')?;
                    let number = match code.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16),
                        None => code.parse(),
                    };
                    char::from_u32(number.ok()?)?
                }
            };
            Some((char, end + 2))
        });
        match decoded {
            Some((char, used)) => {
                out.push(char);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countries_read_from_the_names_cinemeta_lists() {
        let listed = |text| listed_in(text).iter().collect::<Vec<_>>();
        assert_eq!(listed("United States"), [Country::Us]);
        assert_eq!(
            listed("Ireland, United Kingdom, Netherlands, United States"),
            [Country::Us, Country::Uk, Country::Ie]
        );
        assert_eq!(
            listed("Australia,New Zealand, Canada, USA, United States"),
            [Country::Us, Country::Au, Country::Ca, Country::Nz]
        );
        assert_eq!(listed("Netherlands"), []);
        assert!(listed_in("").is_empty());
    }

    #[test]
    fn html_references_in_names_are_decoded() {
        assert_eq!(unescaped("Judith O&apos;Dea"), "Judith O'Dea");
        assert_eq!(unescaped("Tom &amp; Jerry &#8211; &#x41;mok &lt;3"), "Tom & Jerry – Amok <3");
        assert_eq!(unescaped("Fast & Furious; R&D &unknown; &"), "Fast & Furious; R&D &unknown; &");
    }

    #[test]
    fn years_runtimes_and_ratings_read_from_cinemetas_text() {
        assert_eq!(
            [first_year("1968"), first_year("2008–2013"), first_year("2016–"), first_year("")],
            [Some(1968), Some(2008), Some(2016), None]
        );
        assert_eq!(
            [minutes("96 min"), minutes("49min"), minutes("14"), minutes("1h 36min"), minutes("")],
            [Some(96), Some(49), Some(14), None, None]
        );
        assert_eq!([rating_of("7.8"), rating_of(""), rating_of("N/A"), rating_of("11")], [Some(7.8), None, None, None]);
    }

    #[test]
    fn a_series_seasons_run_by_number_with_specials_last() {
        let body = br#"{"meta":{"id":"tt0903747","type":"series","name":"Show","videos":[
            {"season":2,"number":1,"name":"B"},
            {"season":0,"episode":1,"name":"Special"},
            {"season":1,"episode":2,"name":"A2"},
            {"season":1,"episode":1,"name":"A1"},
            {"season":1,"episode":1,"name":"A1 again"},
            {"season":null,"episode":3},
            "not a video"]}}"#;
        let described = described(body, &"tt0903747".parse().unwrap()).unwrap().unwrap();
        let named =
            |e: &EpisodeInfo| format!("{}x{} {}", e.episode.season, e.episode.episode, e.name.as_deref().unwrap());
        let seasons: Vec<Vec<String>> =
            described.details.seasons.iter().map(|s| s.episodes.iter().map(named).collect()).collect();
        assert_eq!(seasons, [vec!["1x1 A1", "1x2 A2"], vec!["2x1 B"], vec!["0x1 Special"]]);
    }

    #[test]
    fn listing_pages_keep_rich_rows_and_has_more() {
        let body = br#"{"metas":[
            {"id":"tt0000001","type":"movie","name":"A &amp; B","releaseInfo":"2024","released":"2024-03-01T00:00:00.000Z",
             "imdbRating":"7.8","genres":["Action","Sci-Fi"],"runtime":"167 min","cast":"Ada Lovelace",
             "country":"United States, Canada","description":"Plot","popularity":3.5,"status":"Ended",
             "poster":"https://images.metahub.space/poster/small/tt0000001/img",
             "background":"https://images.metahub.space/background/medium/tt0000001/img"},
            {"id":"not-a-title","type":"movie","name":"Bad"},
            {"id":"tt0000002","type":"movie"}
        ],"hasMore":false}"#;
        let parsed = page(body, Kind::Film).unwrap();
        assert!(!parsed.has_more);
        assert_eq!(parsed.items.len(), 1);
        let item = &parsed.items[0];
        assert_eq!(item.card.name, "A & B");
        assert_eq!(item.card.rating, Some(7.8));
        assert_eq!(item.genres, ["Action", "Sci-Fi"]);
        assert_eq!(item.released, Some(1_709_251_200));
        assert_eq!(item.runtime_min, Some(167));
        assert_eq!(item.cast, ["Ada Lovelace"]);
        assert_eq!(item.country_names, ["United States", "Canada"]);
        assert_eq!(item.description.as_deref(), Some("Plot"));
        assert_eq!(item.popularity, Some(3.5));
        assert_eq!(item.status, Some(ShowStatus::Ended));
        assert!(item.poster.is_some() && item.background.is_some());

        let no_flag = br#"{"metas":[]}"#;
        assert!(!page(no_flag, Kind::Film).unwrap().has_more);
        let many: Vec<String> =
            (0..50).map(|n| format!(r#"{{"id":"tt{:07}","type":"movie","name":"Film {n}"}}"#, n + 1)).collect();
        let fifty = format!(r#"{{"metas":[{}]}}"#, many.join(","));
        assert!(page(fifty.as_bytes(), Kind::Film).unwrap().has_more);
    }

    #[test]
    fn described_fills_the_extra_fields_from_cinemeta_meta() {
        let body = br#"{"meta":{"id":"tt0903747","type":"series","name":"Show",
            "released":"2008-01-20T00:00:00.000Z","runtime":"49 min","country":"United States, Canada",
            "genre":["Crime","Drama"],"director":"Vince Gilligan","writer":["A","B"],"creator":null,
            "language":"English, Spanish","status":"Continuing","awards":"Won 16 Emmys."}}"#;
        let details = described(body, &"tt0903747".parse().unwrap()).unwrap().unwrap().details;
        assert_eq!(details.released, Some(1_200_787_200));
        assert_eq!(details.runtime_min, Some(49));
        assert_eq!(details.genres, ["Crime", "Drama"]);
        assert_eq!(details.country_names, ["United States", "Canada"]);
        assert_eq!(details.countries, Countries::from([Country::Us, Country::Ca]));
        assert_eq!(details.directors, ["Vince Gilligan"]);
        assert_eq!(details.writers, ["A", "B"]);
        assert!(details.creators.is_empty());
        assert_eq!(details.languages, ["English", "Spanish"]);
        assert_eq!(details.status, Some(ShowStatus::Continuing));
        assert_eq!(details.awards.as_deref(), Some("Won 16 Emmys."));

        let unknown = br#"{"meta":{"id":"tt0903747","type":"series","name":"Show","status":"Other"}}"#;
        let details = described(unknown, &"tt0903747".parse().unwrap()).unwrap().unwrap().details;
        assert_eq!(details.status, None);
    }

    #[test]
    fn an_answer_about_another_title_or_no_title_describes_nothing() {
        let id: TitleId = "tt0063350".parse().unwrap();
        let name = |body: &str| described(body.as_bytes(), &id).unwrap().map(|d| d.details.card.name);
        let film = |id: &str, kind: &str| format!(r#"{{"meta":{{"id":"{id}","type":"{kind}","name":"Film"}}}}"#);
        assert_eq!(name(&film("tt0063350", "movie")).as_deref(), Some("Film"));
        assert_eq!(name(&film("tt0100258", "movie")), None);
        assert_eq!(name(&film("tt0063350", "channel")), None);
        assert_eq!(name("{}"), None);
        assert!(described(b"[]", &id).is_err());
    }
}
