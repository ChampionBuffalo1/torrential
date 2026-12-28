//! Films and series: their details, pictures, and what to search for to find one.

use std::sync::Arc;
use std::time::{Duration, Instant};

use torrential_core::catalog::Country;
use torrential_core::catalog::Episode;
use torrential_core::catalog::{CatalogItem, CatalogPage, CatalogSort, CatalogType};
use torrential_core::metrics::{
    self, CatalogBrowseOutcome, CatalogBrowseSort, CatalogValidation, TitleArtKind, TitleArtOutcome,
};
use torrential_core::title::normalized;
use torrential_core::{
    Art, ArtKind, EpisodeInfo, Error, ErrorCode, Kind, Language, Season, TitleCard, TitleDetails, TitleId,
};
use torrential_search::catalog::{BrowseRequest, Catalog, CatalogConfig, ImageFormat, Picture};
use url::Url;

use super::super::BoxFuture;

pub trait CatalogPort: Send + Sync {
    /// False when config.yaml turns title lookups off. The catalog then answers only from what it
    /// keeps on this machine.
    fn online(&self) -> bool;
    /// Films and series named like `words`, exact names first. Empty when lookups are off.
    fn search<'a>(&'a self, words: &'a str) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>>;
    fn title<'a>(&'a self, id: &'a TitleId) -> BoxFuture<'a, Result<TitleDetails, Error>>;
    /// The copy of `id`'s details kept on this machine, however old, without the network.
    fn kept<'a>(&'a self, id: &'a TitleId) -> BoxFuture<'a, Option<TitleDetails>>;
    /// The titles of `card`'s kind under its normalized name, `card` among them, in the order the
    /// catalog lists them.
    fn namesakes<'a>(&'a self, card: &'a TitleCard) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>>;
    /// The series `name` is credited on as a writer or director, other than `not`.
    fn by_person<'a>(&'a self, name: &'a str, not: &'a TitleId) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>>;
    /// The other names the releases of an anime go by, such as its romaji title. `None` for any
    /// other title, and when they cannot be looked up.
    fn anime<'a>(&'a self, details: &'a TitleDetails) -> BoxFuture<'a, Option<Vec<String>>>;
    /// The languages a title was made in, looked up for at most `within`. Empty when they are not
    /// known.
    fn languages<'a>(&'a self, details: &'a TitleDetails, within: Duration) -> BoxFuture<'a, Vec<Language>>;
    fn art<'a>(&'a self, id: &'a TitleId, kind: ArtKind) -> BoxFuture<'a, Result<Picture, Error>>;
    fn picture_address<'a>(&'a self, id: &'a TitleId, kind: ArtKind) -> BoxFuture<'a, Result<Option<Url>, Error>>;
    fn browse<'a>(&'a self, request: &'a BrowseRequest) -> BoxFuture<'a, Result<CatalogPage, Error>>;
}

pub struct Live(Catalog);

impl Live {
    pub fn new(config: &CatalogConfig) -> Result<Self, Error> {
        Catalog::new(config).map(Self)
    }
}

impl CatalogPort for Live {
    fn online(&self) -> bool {
        self.0.online()
    }

    fn search<'a>(&'a self, words: &'a str) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>> {
        Box::pin(self.0.search(words))
    }

    fn title<'a>(&'a self, id: &'a TitleId) -> BoxFuture<'a, Result<TitleDetails, Error>> {
        Box::pin(self.0.title(id))
    }

    fn kept<'a>(&'a self, id: &'a TitleId) -> BoxFuture<'a, Option<TitleDetails>> {
        Box::pin(self.0.kept_title(id))
    }

    fn namesakes<'a>(&'a self, card: &'a TitleCard) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>> {
        Box::pin(self.0.namesakes(card))
    }

    fn by_person<'a>(&'a self, name: &'a str, not: &'a TitleId) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>> {
        Box::pin(self.0.by_person(name, not))
    }

    fn anime<'a>(&'a self, details: &'a TitleDetails) -> BoxFuture<'a, Option<Vec<String>>> {
        Box::pin(self.0.anime(details))
    }

    fn languages<'a>(&'a self, details: &'a TitleDetails, within: Duration) -> BoxFuture<'a, Vec<Language>> {
        Box::pin(self.0.languages(details, within))
    }

    fn art<'a>(&'a self, id: &'a TitleId, kind: ArtKind) -> BoxFuture<'a, Result<Picture, Error>> {
        Box::pin(self.0.art(id, kind))
    }

    fn picture_address<'a>(&'a self, id: &'a TitleId, kind: ArtKind) -> BoxFuture<'a, Result<Option<Url>, Error>> {
        Box::pin(self.0.picture_address(id, kind))
    }

    fn browse<'a>(&'a self, request: &'a BrowseRequest) -> BoxFuture<'a, Result<CatalogPage, Error>> {
        Box::pin(self.0.browse(request))
    }
}

/// A 1 by 1 pixel PNG picture.
const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Answers without the network: Night of the Living Dead (tt0063350), its 1990 remake
/// (tt0100258), and Harbor Lights (tt9999901), a series of two seasons with a special and an
/// episode that has not aired. Every picture it has is one pixel.
pub struct Fake {
    titles: Vec<TitleDetails>,
    /// False when its search is unreachable. It still describes each title, as the real catalog
    /// does from the copy it keeps on this machine.
    searches: bool,
}

impl Default for Fake {
    fn default() -> Self {
        Self { titles: vec![night(), remake(), harbor_lights()], searches: true }
    }
}

fn card(id: &str, kind: Kind, name: &str, year: u16, rating: f32) -> TitleCard {
    TitleCard {
        id: id.parse().expect("fake title IDs are valid"),
        kind,
        name: name.into(),
        year: Some(year),
        rating: Some(rating),
    }
}

fn night() -> TitleDetails {
    TitleDetails {
        card: card("tt0063350", Kind::Film, "Night of the Living Dead", 1968, 7.8),
        synopsis: Some("Strangers shelter in a farmhouse while the dead walk outside.".into()),
        genres: vec!["Horror".into(), "Thriller".into()],
        runtime_min: Some(96),
        cast: vec!["Duane Jones".into(), "Judith O'Dea".into(), "Karl Hardman".into()],
        countries: [Country::Us].into(),
        art: Art { poster: true, background: true, logo: true },
        seasons: Vec::new(),
        directors: Vec::new(),
        writers: Vec::new(),
        released: None,
        awards: None,
        status: None,
        country_names: Vec::new(),
        trailers: Vec::new(),
        tmdb_id: None,
        tvdb_id: None,
    }
}

fn remake() -> TitleDetails {
    TitleDetails {
        card: card("tt0100258", Kind::Film, "Night of the Living Dead", 1990, 6.9),
        synopsis: None,
        genres: vec!["Horror".into()],
        runtime_min: Some(88),
        cast: vec!["Tony Todd".into(), "Patricia Tallman".into()],
        countries: [Country::Us].into(),
        art: Art::default(),
        seasons: Vec::new(),
        directors: Vec::new(),
        writers: Vec::new(),
        released: None,
        awards: None,
        status: None,
        country_names: Vec::new(),
        trailers: Vec::new(),
        tmdb_id: None,
        tvdb_id: None,
    }
}

/// Never, as far as a test runs.
const UNAIRED: i64 = 4_102_444_800;

fn harbor_lights() -> TitleDetails {
    let episode = |season, episode, name: &str, aired, thumbnail| EpisodeInfo {
        episode: Episode { season, episode },
        name: Some(name.into()),
        aired,
        overview: None,
        thumbnail,
    };
    let seasons = vec![
        Season { number: 0, episodes: vec![episode(0, 1, "Lights Out", Some(1_608_768_000), false)] },
        Season {
            number: 1,
            episodes: vec![
                episode(1, 1, "Pilot", Some(1_556_668_800), true),
                episode(1, 2, "Undertow", Some(1_557_273_600), true),
                episode(1, 3, "Fog Bell", Some(1_557_878_400), false),
            ],
        },
        Season {
            number: 2,
            episodes: vec![
                episode(2, 1, "Return", Some(1_588_291_200), false),
                episode(2, 2, "Tide Tables", Some(UNAIRED), false),
                episode(2, 3, "Untitled", None, false),
            ],
        },
    ];
    TitleDetails {
        card: card("tt9999901", Kind::Series, "Harbor Lights", 2019, 8.1),
        synopsis: Some("A lighthouse keeper's family runs a harbor town's only inn.".into()),
        genres: vec!["Drama".into()],
        runtime_min: Some(44),
        cast: vec!["Ada Byrne".into()],
        countries: [Country::Ie].into(),
        art: Art { poster: true, background: false, logo: false },
        seasons,
        directors: Vec::new(),
        writers: Vec::new(),
        released: None,
        awards: None,
        status: None,
        country_names: Vec::new(),
        trailers: Vec::new(),
        tmdb_id: None,
        tvdb_id: None,
    }
}

fn has_picture(details: &TitleDetails, kind: ArtKind) -> bool {
    match kind {
        ArtKind::Poster => details.art.poster,
        ArtKind::Background => details.art.background,
        ArtKind::Logo => details.art.logo,
        ArtKind::Trailer => !details.trailers.is_empty(),
        ArtKind::Thumbnail(e) => {
            details.seasons.iter().flat_map(|s| &s.episodes).any(|info| info.episode == e && info.thumbnail)
        }
    }
}

impl Fake {
    /// A catalog whose search is unreachable, so it finds no title by name and no namesakes.
    #[cfg(test)]
    pub fn without_search() -> Self {
        Self { searches: false, ..Self::default() }
    }

    fn searched<T>(&self, found: T) -> Result<T, Error> {
        match self.searches {
            true => Ok(found),
            false => Err(Error::new(ErrorCode::FetchFailed, "cannot search IMDb or Cinemeta: no network")),
        }
    }

    fn find(&self, id: &TitleId) -> Result<&TitleDetails, Error> {
        self.titles
            .iter()
            .find(|t| t.card.id == *id)
            .ok_or_else(|| Error::new(ErrorCode::NotFound, format!("Cinemeta has no film or series {id}")))
    }

    fn browsed(&self, request: &BrowseRequest) -> Result<CatalogPage, Error> {
        let started = Instant::now();
        if request.cursor.is_some() {
            metrics::catalog_validation_error(CatalogValidation::CursorFormat);
            return Err(Error::new(ErrorCode::Usage, "the cursor is not one this engine gave for these filters")
                .with_hint("start over without a cursor"));
        }
        let genre = match &request.genre {
            Some(raw) => Some(
                torrential_search::catalog::canonical_genre(raw)
                    .ok_or_else(|| {
                        metrics::catalog_validation_error(CatalogValidation::Filter);
                        Error::new(ErrorCode::Usage, format!("{raw} is not an approved genre"))
                            .with_hint(format!("use one of: {}", torrential_search::catalog::GENRES.join(", ")))
                    })?
                    .to_string(),
            ),
            None => None,
        };
        let kinds: &[Kind] = match request.kind {
            CatalogType::All => &[Kind::Film, Kind::Series],
            CatalogType::Movies => &[Kind::Film],
            CatalogType::Shows => &[Kind::Series],
        };
        let current = torrential_search::catalog::current_year();
        let wanted_year = match request.sort {
            CatalogSort::New => Some(request.year.unwrap_or(current)),
            _ => request.year,
        };
        let min_rating = request.min_rating.filter(|rating| *rating > 0.0);
        let mut per_kind: Vec<Vec<CatalogItem>> = kinds
            .iter()
            .map(|&kind| {
                let mut items: Vec<CatalogItem> = self
                    .titles
                    .iter()
                    .filter(|title| title.card.kind == kind)
                    .filter(|_| {
                        if request.sort == CatalogSort::New
                            && let Some(year) = request.year
                        {
                            let oldest = match kind {
                                Kind::Film => torrential_search::catalog::OLDEST_YEAR,
                                Kind::Series => torrential_search::catalog::SERIES_OLDEST_YEAR,
                            };
                            if !(oldest..=current).contains(&year) {
                                return false;
                            }
                        }
                        true
                    })
                    .filter(|title| {
                        genre
                            .as_deref()
                            .is_none_or(|genre| title.genres.iter().any(|listed| listed.eq_ignore_ascii_case(genre)))
                    })
                    .filter(|title| wanted_year.is_none_or(|year| title.card.year == Some(year)))
                    .filter(|title| min_rating.is_none_or(|min| title.card.rating.is_some_and(|rating| rating >= min)))
                    .map(|title| CatalogItem { card: title.card.clone(), genres: title.genres.clone() })
                    .collect();
                match request.sort {
                    CatalogSort::Featured => items.sort_by(|a, b| {
                        b.card
                            .rating
                            .partial_cmp(&a.card.rating)
                            .unwrap_or(std::cmp::Ordering::Equal)
                            .then_with(|| a.card.id.cmp(&b.card.id))
                    }),
                    CatalogSort::New => {
                        items.sort_by(|a, b| b.card.year.cmp(&a.card.year).then_with(|| a.card.id.cmp(&b.card.id)))
                    }
                    CatalogSort::Popular => {}
                }
                items
            })
            .collect();
        let items = if per_kind.len() == 1 {
            per_kind.pop().unwrap_or_default()
        } else {
            let mut iterators: Vec<_> = per_kind.into_iter().map(Vec::into_iter).collect();
            let mut interleaved = Vec::new();
            loop {
                let mut any = false;
                for iterator in &mut iterators {
                    if let Some(item) = iterator.next() {
                        interleaved.push(item);
                        any = true;
                    }
                }
                if !any {
                    break;
                }
            }
            interleaved
        };
        let sort = match request.sort {
            CatalogSort::Popular => CatalogBrowseSort::Popular,
            CatalogSort::Featured => CatalogBrowseSort::Featured,
            CatalogSort::New => CatalogBrowseSort::New,
        };
        metrics::catalog_browse(sort, CatalogBrowseOutcome::Ok, started.elapsed().as_secs_f64());
        metrics::catalog_browse_stats(sort, 0, items.len());
        Ok(CatalogPage { items, next_cursor: None, offline: false, stale: false, truncated: false })
    }
}

impl CatalogPort for Fake {
    fn online(&self) -> bool {
        true
    }

    fn search<'a>(&'a self, words: &'a str) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>> {
        let words = normalized(words);
        let named = |t: &&TitleDetails| !words.is_empty() && normalized(&t.card.name).contains(&words);
        let (exact, rest): (Vec<_>, Vec<_>) =
            self.titles.iter().filter(named).partition(|t| normalized(&t.card.name) == words);
        let cards = self.searched(exact.into_iter().chain(rest).map(|t| t.card.clone()).collect());
        Box::pin(async move { cards })
    }

    fn title<'a>(&'a self, id: &'a TitleId) -> BoxFuture<'a, Result<TitleDetails, Error>> {
        let found = self.find(id).cloned();
        Box::pin(async move { found })
    }

    fn kept<'a>(&'a self, id: &'a TitleId) -> BoxFuture<'a, Option<TitleDetails>> {
        let found = self.find(id).ok().cloned();
        Box::pin(async move { found })
    }

    fn namesakes<'a>(&'a self, card: &'a TitleCard) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>> {
        let name = normalized(&card.name);
        let same = self.titles.iter().filter(|t| t.card.kind == card.kind && normalized(&t.card.name) == name);
        let cards = self.searched(same.map(|t| t.card.clone()).collect());
        Box::pin(async move { cards })
    }

    fn by_person<'a>(&'a self, name: &'a str, not: &'a TitleId) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>> {
        let mut cards: Vec<TitleCard> = self
            .titles
            .iter()
            .filter(|t| t.card.kind == Kind::Series && t.card.id != *not)
            .filter(|t| t.writers.iter().chain(&t.directors).any(|credit| credit == name))
            .filter(|t| !t.genres.iter().any(|genre| genre == "Short"))
            .take(10)
            .map(|t| t.card.clone())
            .collect();
        if cards.len() < 3 {
            cards.clear();
        }
        let cards = self.searched(cards);
        Box::pin(async move { cards })
    }

    fn anime<'a>(&'a self, _: &'a TitleDetails) -> BoxFuture<'a, Option<Vec<String>>> {
        Box::pin(async { None })
    }

    /// Every title it has is in English.
    fn languages<'a>(&'a self, _: &'a TitleDetails, _: Duration) -> BoxFuture<'a, Vec<Language>> {
        Box::pin(async { Language::of("English").into_iter().collect() })
    }

    fn art<'a>(&'a self, id: &'a TitleId, kind: ArtKind) -> BoxFuture<'a, Result<Picture, Error>> {
        let found = self.find(id).and_then(|t| {
            has_picture(t, kind)
                .then(|| Picture { bytes: Arc::new(PIXEL.to_vec()), format: ImageFormat::Png })
                .ok_or_else(|| Error::new(ErrorCode::NotFound, format!("Cinemeta names no such picture for {id}")))
        });
        let art_kind = match kind {
            ArtKind::Poster => TitleArtKind::Poster,
            ArtKind::Background => TitleArtKind::Background,
            ArtKind::Logo => TitleArtKind::Logo,
            ArtKind::Trailer => TitleArtKind::Trailer,
            ArtKind::Thumbnail(_) => TitleArtKind::Thumbnail,
        };
        let outcome = if found.is_ok() { TitleArtOutcome::Fetched } else { TitleArtOutcome::MissNoAddress };
        metrics::title_art_request(art_kind, outcome);
        Box::pin(async move { found })
    }

    fn picture_address<'a>(&'a self, id: &'a TitleId, kind: ArtKind) -> BoxFuture<'a, Result<Option<Url>, Error>> {
        let found = self.find(id).map(|t| {
            has_picture(t, kind).then(|| {
                let kind = match kind {
                    ArtKind::Poster => "poster".to_string(),
                    ArtKind::Background => "background".to_string(),
                    ArtKind::Logo => "logo".to_string(),
                    ArtKind::Trailer => {
                        t.trailers.first().map_or_else(|| "trailer".to_string(), |id| format!("trailer-{id}"))
                    }
                    ArtKind::Thumbnail(e) => format!("s{}e{}", e.season, e.episode),
                };
                Url::parse(&format!("https://pictures.test/{id}/{kind}.jpg")).expect("fake picture URLs are valid")
            })
        });
        Box::pin(async move { found })
    }

    fn browse<'a>(&'a self, request: &'a BrowseRequest) -> BoxFuture<'a, Result<CatalogPage, Error>> {
        let page = self.browsed(request);
        Box::pin(async move { page })
    }
}

#[cfg(test)]
mod tests {
    use torrential_core::title::{Namesakes, Wanted};

    use super::*;

    #[test]
    fn a_title_is_wanted_by_its_name_year_and_whether_another_shares_the_name() {
        let (night, remake, series) = (night(), remake(), harbor_lights());
        let both = [night.card.clone(), remake.card.clone()];
        let read = |details: &TitleDetails, namesakes: &[TitleCard], episode| {
            Wanted::of(details, namesakes, episode).map(|w| (w.year, w.namesakes, w.runtime, w.season_episodes))
        };
        let minutes = |m: u64| Some(Duration::from_secs(m * 60));
        assert_eq!(read(&night, &both, None), Ok((Some(1968), Namesakes::Leading, minutes(96), None)));
        assert_eq!(read(&remake, &both, None), Ok((Some(1990), Namesakes::Shadowed, minutes(88), None)));
        assert_eq!(read(&night, &both[..1], None), Ok((Some(1968), Namesakes::None, minutes(96), None)));
        assert_eq!(read(&night, &[], None), Ok((Some(1968), Namesakes::None, minutes(96), None)));
        assert_eq!(read(&remake, &both[1..], None), Ok((Some(1990), Namesakes::None, minutes(88), None)));
        let years = |namesakes: &[TitleCard]| {
            let wanted = Wanted::of(&night, namesakes, None).unwrap();
            (wanted.year, wanted.second_year, wanted.rival_years)
        };
        let listed = TitleCard { year: Some(1966), ..night.card.clone() };
        assert_eq!(years(&[remake.card.clone(), listed]), (Some(1968), Some(1966), vec![1990]));
        let undated = TitleCard { year: None, ..night.card.clone() };
        for rows in [vec![remake.card.clone()], vec![undated, remake.card.clone()]] {
            assert_eq!(years(&rows), (Some(1968), None, vec![]), "without its second year a rival tells nothing");
        }
        let episode = |season, episode| Some(Episode { season, episode });
        assert_eq!(read(&series, &[], episode(1, 2)), Ok((Some(2019), Namesakes::None, minutes(44), Some(3))));
        assert_eq!(read(&series, &[], episode(0, 1)), Ok((Some(2019), Namesakes::None, minutes(44), Some(1))));

        let refused = |details: &TitleDetails, episode| {
            let e = Wanted::of(details, &[], episode).unwrap_err();
            (e.code, e.message)
        };
        assert_eq!(
            refused(&night, episode(1, 1)),
            (ErrorCode::NotFound, "Night of the Living Dead is a film, so it has no S01E01".into())
        );
        assert_eq!(
            refused(&series, episode(3, 1)),
            (ErrorCode::NotFound, "S03E01 is not an episode of Harbor Lights".into())
        );
        assert_eq!(
            refused(&series, episode(1, 4)),
            (ErrorCode::NotFound, "S01E04 is not an episode of Harbor Lights".into())
        );
        assert_eq!(
            refused(&series, None),
            (ErrorCode::Usage, "Harbor Lights is a series, so name one of its episodes".into())
        );
    }
}
