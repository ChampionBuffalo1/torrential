//! Explore's catalog browsing and Home's trending rails.

use serde_json::Value;
use torrential_core::catalog::{CatalogPage, CatalogSort, CatalogType, ExploreOptions, HomeTrending, YearRange};
use torrential_core::metrics::{self, CatalogValidation, HomeTrendingOutcome};
use torrential_core::{Error, ErrorCode, TitleCard};
use torrential_search::catalog::{
    BrowseRequest, GENRES, OLDEST_YEAR, canonical_genre, current_year, genres, year_options,
};

use super::super::ctx::Ctx;
use super::super::http::Request;
use super::value;

const TRENDING_MOST: usize = 6;
const MAX_CURSOR_BYTES: usize = 4096;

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
        Some(text) => match YearRange::parse(&text, OLDEST_YEAR, current) {
            Some(range) => Some(range),
            None => {
                return Err(rejected(
                    format!("year={text} is not a year or range from {OLDEST_YEAR} to {current}"),
                    format!("use a year from {OLDEST_YEAR} to {current}, or a range such as 2020-2024"),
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

/// `GET /api/home/trending`: the first Popular page's films and series for Home's rails.
pub(super) async fn trending(ctx: &Ctx) -> Result<Value, Error> {
    let movies_request = BrowseRequest {
        kind: CatalogType::Movies,
        sort: CatalogSort::Popular,
        genre: None,
        year: None,
        min_rating: None,
        cursor: None,
    };
    let shows_request = BrowseRequest { kind: CatalogType::Shows, ..movies_request.clone() };
    let (movies, shows) =
        tokio::join!(ctx.titles.catalog.browse(&movies_request), ctx.titles.catalog.browse(&shows_request));
    let (movies, shows) = match (movies, shows) {
        (Ok(movies), Ok(shows)) => (movies, shows),
        (Err(error), _) | (_, Err(error)) => {
            metrics::home_trending(HomeTrendingOutcome::Failed);
            return Err(error);
        }
    };
    let offline = movies.offline || shows.offline;
    let stale = movies.stale || shows.stale;
    let outcome = if offline {
        HomeTrendingOutcome::Offline
    } else if stale {
        HomeTrendingOutcome::Stale
    } else {
        HomeTrendingOutcome::Ok
    };
    metrics::home_trending(outcome);
    let cards = |page: CatalogPage| -> Vec<TitleCard> {
        page.items.into_iter().take(TRENDING_MOST).map(|item| item.card).collect()
    };
    value(HomeTrending { movies: cards(movies), shows: cards(shows), offline, stale })
}

fn rejected(message: impl Into<String>, hint: impl Into<String>, reason: CatalogValidation) -> Error {
    metrics::catalog_validation_error(reason);
    Error::new(ErrorCode::Usage, message).with_hint(hint)
}
