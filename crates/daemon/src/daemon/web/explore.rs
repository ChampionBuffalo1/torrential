//! Explore's catalog browsing and Home's themed discovery rails.

use serde_json::Value;
use torrential_core::catalog::{CatalogPage, CatalogSort, CatalogType, ExploreOptions, HomeRail, HomeTrending};
use torrential_core::metrics::{self, CatalogValidation, HomeTrendingOutcome};
use torrential_core::{Error, ErrorCode, TitleCard};
use torrential_search::catalog::{
    BrowseRequest, GENRES, OLDEST_YEAR, canonical_genre, current_year, genres, year_options,
};

use super::super::ctx::Ctx;
use super::super::http::Request;
use super::value;

const TRENDING_MOST: usize = 10;
const MAX_CURSOR_BYTES: usize = 4096;
/// How long Home stays on one themed pair before rotating to the next.
const ROTATION_SECONDS: i64 = 12 * 60 * 60;
/// The fixed rails before the genre themes: Trending, Top rated, New.
const FIXED_THEMES: usize = 3;

/// A themed catalog query Home's rails rotate through.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Theme {
    Trending,
    TopRated,
    New,
    Genre(&'static str),
}

impl Theme {
    /// How many themes are in one rotation: the fixed ones and each approved genre.
    const COUNT: usize = FIXED_THEMES + GENRES.len();

    fn at(index: usize) -> Self {
        match index {
            0 => Self::Trending,
            1 => Self::TopRated,
            2 => Self::New,
            other => Self::Genre(GENRES[(other - FIXED_THEMES) % GENRES.len()]),
        }
    }

    fn title(self, kind: CatalogType) -> String {
        let noun = match kind {
            CatalogType::Movies => "movies",
            CatalogType::Shows => "TV shows",
            CatalogType::All => "titles",
        };
        match self {
            Self::Trending => format!("Trending {noun}"),
            Self::TopRated => format!("Top rated {noun}"),
            Self::New => format!("New {noun}"),
            Self::Genre(genre) => format!("{genre} {noun}"),
        }
    }

    fn request(self, kind: CatalogType) -> BrowseRequest {
        let (sort, genre) = match self {
            Self::Trending => (CatalogSort::Popular, None),
            Self::TopRated => (CatalogSort::Featured, None),
            Self::New => (CatalogSort::New, None),
            Self::Genre(genre) => (CatalogSort::Popular, Some(genre.to_string())),
        };
        BrowseRequest { kind, sort, genre, year: None, min_rating: None, cursor: None }
    }
}

/// The theme Home shows in the twelve-hour slot that contains `now`.
fn rotating_theme(now: i64) -> Theme {
    let slot = now.div_euclid(ROTATION_SECONDS).rem_euclid(Theme::COUNT as i64) as usize;
    Theme::at(slot)
}

/// `GET /api/explore`: one page of the selected Cinemeta catalog, filtered locally.
pub(super) async fn browse(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let kind_value = request.param("type");
    let kind = match kind_value.as_deref() {
        None | Some("all") => CatalogType::All,
        Some("movies") => CatalogType::Movies,
        Some("shows") => CatalogType::Shows,
        Some(other) => {
            return Err(rejected(
                format!("{other} is not a type"),
                "use all, movies, or shows",
                CatalogValidation::Filter,
            ));
        }
    };
    let genre = match request.param("genre") {
        None => None,
        Some(raw) => Some(
            canonical_genre(&raw)
                .ok_or_else(|| {
                    rejected(
                        format!("{raw} is not a genre"),
                        format!("use one of: {}", GENRES.join(", ")),
                        CatalogValidation::Filter,
                    )
                })?
                .to_string(),
        ),
    };
    let current = current_year();
    let year = match request.param("year") {
        None => None,
        Some(text) => match text.parse::<u16>() {
            Ok(year) if (OLDEST_YEAR..=current).contains(&year) => Some(year),
            _ => {
                return Err(rejected(
                    format!("year={text} is not a year from {OLDEST_YEAR} to {current}"),
                    format!("use a year from {OLDEST_YEAR} to {current}"),
                    CatalogValidation::Filter,
                ));
            }
        },
    };
    let rating = match request.param("rating") {
        None => None,
        Some(text) => match text.parse::<f32>() {
            Ok(rating) if rating.is_finite() && (0.0..=10.0).contains(&rating) => (rating != 0.0).then_some(rating),
            _ => {
                return Err(rejected(
                    format!("rating={text} is not a number from 0 to 10"),
                    "use a number from 0 to 10",
                    CatalogValidation::Filter,
                ));
            }
        },
    };
    let sort_value = request.param("sort");
    let sort = match sort_value.as_deref() {
        None | Some("popular") => CatalogSort::Popular,
        Some("featured") => CatalogSort::Featured,
        Some("new") => CatalogSort::New,
        Some(other) => {
            return Err(rejected(
                format!("{other} is not a sort"),
                "use popular, featured, or new",
                CatalogValidation::Filter,
            ));
        }
    };
    let cursor = request.param("cursor");
    if cursor.as_ref().is_some_and(|cursor| cursor.len() > MAX_CURSOR_BYTES) {
        return Err(rejected(
            "the cursor is longer than 4096 bytes",
            "start over without a cursor",
            CatalogValidation::CursorSize,
        ));
    }
    let request = BrowseRequest { kind, sort, genre, year, min_rating: rating, cursor };
    value(ctx.titles.catalog.browse(&request).await?)
}

/// `GET /api/explore/options`: the genres and years Explore may filter by. Never touches the network.
pub(super) fn options(ctx: &Ctx) -> Result<Value, Error> {
    value(ExploreOptions {
        online: ctx.titles.catalog.online(),
        genres: genres().iter().map(|genre| (*genre).to_string()).collect(),
        years: year_options(),
        current_year: current_year(),
    })
}

/// `GET /api/home/trending`: the current themed rails for Home, one for films and one for series.
pub(super) async fn trending(ctx: &Ctx) -> Result<Value, Error> {
    let theme = rotating_theme(torrential_core::time::now());
    let (movies, shows) =
        tokio::join!(load_rail(ctx, CatalogType::Movies, theme), load_rail(ctx, CatalogType::Shows, theme));
    let (movies, shows) = match (movies, shows) {
        (Ok(movies), Ok(shows)) => (movies, shows),
        (Err(error), _) | (_, Err(error)) => {
            metrics::home_trending(HomeTrendingOutcome::Failed);
            return Err(error);
        }
    };
    let offline = movies.0.offline || shows.0.offline;
    let stale = movies.0.stale || shows.0.stale;
    let outcome = if offline {
        HomeTrendingOutcome::Offline
    } else if stale {
        HomeTrendingOutcome::Stale
    } else {
        HomeTrendingOutcome::Ok
    };
    metrics::home_trending(outcome);
    let rail = |kind: CatalogType, (page, shown): (CatalogPage, Theme)| -> Option<HomeRail> {
        let cards: Vec<TitleCard> = page.items.into_iter().take(TRENDING_MOST).map(|item| item.card).collect();
        if cards.is_empty() {
            return None;
        }
        let request = shown.request(kind);
        Some(HomeRail { title: shown.title(kind), kind, sort: request.sort, genre: request.genre, cards })
    };
    let rails: Vec<HomeRail> =
        [rail(CatalogType::Movies, movies), rail(CatalogType::Shows, shows)].into_iter().flatten().collect();
    value(HomeTrending { rails, offline, stale })
}

/// Fetches one rail's page, falling back to the kind's Trending page when the day's theme has no
/// titles. Returns the page and the theme actually shown.
async fn load_rail(ctx: &Ctx, kind: CatalogType, theme: Theme) -> Result<(CatalogPage, Theme), Error> {
    let page = ctx.titles.catalog.browse(&theme.request(kind)).await?;
    if !page.items.is_empty() || theme == Theme::Trending {
        return Ok((page, theme));
    }
    let page = ctx.titles.catalog.browse(&Theme::Trending.request(kind)).await?;
    Ok((page, Theme::Trending))
}

fn rejected(message: impl Into<String>, hint: impl Into<String>, reason: CatalogValidation) -> Error {
    metrics::catalog_validation_error(reason);
    Error::new(ErrorCode::Usage, message).with_hint(hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_rotates_its_themed_rails_every_twelve_hours_and_repeats_after_each_theme() {
        assert_eq!(ROTATION_SECONDS, 12 * 60 * 60);
        let slot = |number: i64| rotating_theme(number * ROTATION_SECONDS);
        assert_eq!(
            (slot(0), rotating_theme(ROTATION_SECONDS - 1), slot(1), slot(2), slot(3)),
            (Theme::Trending, Theme::Trending, Theme::TopRated, Theme::New, Theme::Genre("Action"))
        );
        let last = i64::try_from(Theme::COUNT).unwrap() - 1;
        assert_eq!(slot(last), Theme::Genre("Western"));
        assert_eq!(slot(last + 1), Theme::Trending);
        let genres: Vec<&str> = (FIXED_THEMES..Theme::COUNT)
            .map(|index| match Theme::at(index) {
                Theme::Genre(genre) => genre,
                other => panic!("{other:?} is not a genre theme"),
            })
            .collect();
        assert_eq!(genres, GENRES);
    }

    #[test]
    fn each_theme_names_its_rails_and_asks_the_catalog_for_them() {
        assert_eq!(
            (
                Theme::Trending.title(CatalogType::Movies),
                Theme::Trending.title(CatalogType::Shows),
                Theme::TopRated.title(CatalogType::Movies),
                Theme::TopRated.title(CatalogType::Shows),
                Theme::New.title(CatalogType::Movies),
                Theme::New.title(CatalogType::Shows),
                Theme::Genre("Action").title(CatalogType::Movies),
                Theme::Genre("Action").title(CatalogType::Shows),
            ),
            (
                "Trending movies".to_string(),
                "Trending TV shows".to_string(),
                "Top rated movies".to_string(),
                "Top rated TV shows".to_string(),
                "New movies".to_string(),
                "New TV shows".to_string(),
                "Action movies".to_string(),
                "Action TV shows".to_string(),
            )
        );
        let request = |theme: Theme, kind| {
            let request = theme.request(kind);
            (request.kind, request.sort, request.genre, request.year, request.min_rating, request.cursor)
        };
        assert_eq!(
            request(Theme::Trending, CatalogType::Movies),
            (CatalogType::Movies, CatalogSort::Popular, None, None, None, None)
        );
        assert_eq!(
            request(Theme::TopRated, CatalogType::Shows),
            (CatalogType::Shows, CatalogSort::Featured, None, None, None, None)
        );
        assert_eq!(
            request(Theme::New, CatalogType::Movies),
            (CatalogType::Movies, CatalogSort::New, None, None, None, None)
        );
        assert_eq!(
            request(Theme::Genre("Action"), CatalogType::Shows),
            (CatalogType::Shows, CatalogSort::Popular, Some("Action".to_string()), None, None, None)
        );
    }
}
