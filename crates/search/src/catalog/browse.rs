//! Browsing Cinemeta's catalogs: query plans, local filters, resumable cursors, source page
//! caching, and bounded concurrent fetching.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::join_all;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use tokio::time::Instant;
use torrential_core::catalog::{CatalogItem, CatalogPage, CatalogSort, CatalogType};
use torrential_core::metrics::{
    self, CacheKind, CacheOperation, CatalogBrowseEmptyState, CatalogBrowseOutcome, CatalogBrowseSort,
    CatalogCacheEvent, CatalogFilterReason, CatalogStreamEnd, CatalogValidation, CinemetaCatalog, CinemetaEndpoint,
    CinemetaOutcome,
};
use torrential_core::{Error, ErrorCode, Kind, TitleId};
use url::Url;

use super::Catalog;
use super::cinemeta::{self, ListingItem, ListingPage};
use super::fetch_outcome;
use crate::flight::SingleFlight;
use crate::http::{FetchError, Http};
use crate::store::{self, Store};

pub(crate) const CATALOG_CONCURRENCY: usize = 4;
/// The approved genres, in the manifest's order, for every type.
pub const GENRES: [&str; 19] = [
    "Action",
    "Adventure",
    "Animation",
    "Biography",
    "Comedy",
    "Crime",
    "Documentary",
    "Drama",
    "Family",
    "Fantasy",
    "History",
    "Horror",
    "Mystery",
    "Romance",
    "Sci-Fi",
    "Sport",
    "Thriller",
    "War",
    "Western",
];
/// The oldest year the movie catalog covers.
pub const OLDEST_YEAR: u16 = 1920;
/// The oldest year the series catalog covers.
pub const SERIES_OLDEST_YEAR: u16 = 1960;

const SOURCE_PAGE: u32 = 50;
const PAGE_SIZE: usize = 24;
const SCAN_ROWS_PER_REQUEST: usize = 300;
const MAX_SCANNED_PAGES: u32 = 60;
const CATALOG_FRESH_FOR: Duration = Duration::from_secs(6 * 60 * 60);
const CATALOG_BUDGET: u64 = 64 << 20;
const HOT_PAGES: usize = 128;
const MAX_CURSOR_BYTES: usize = 4096;
const LOOKUP_WITHIN: Duration = Duration::from_secs(8);
const LARGEST_LISTING: usize = 1 << 20;
const MAX_FLIGHTS: usize = 256;
const BASE64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const VALUE_SET: AsciiSet = NON_ALPHANUMERIC.remove(b'-');

/// What one Explore request asks Cinemeta for.
#[derive(Clone, Debug)]
pub struct BrowseRequest {
    pub kind: CatalogType,
    pub sort: CatalogSort,
    pub genre: Option<String>,
    pub year: Option<u16>,
    pub min_rating: Option<f32>,
    pub cursor: Option<String>,
}

/// The approved genres, in order.
pub fn genres() -> &'static [&'static str] {
    &GENRES
}

/// The canonical spelling of an approved genre, ignoring ASCII case.
pub fn canonical_genre(text: &str) -> Option<&'static str> {
    let text = text.trim();
    GENRES.iter().copied().find(|genre| genre.eq_ignore_ascii_case(text))
}

/// The current UTC year.
pub fn current_year() -> u16 {
    let now = torrential_core::time::now();
    time::OffsetDateTime::from_unix_timestamp(now).map_or(1970, |at| at.year() as u16)
}

/// The manifest year range from the current year down to the oldest movie year.
pub fn year_options() -> Vec<u16> {
    let current = current_year();
    (OLDEST_YEAR..=current).rev().collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Stream {
    Top,
    Rating,
    Year,
}

impl Stream {
    fn name(self) -> &'static str {
        match self {
            Stream::Top => "top",
            Stream::Rating => "imdbRating",
            Stream::Year => "year",
        }
    }

    fn of(sort: CatalogSort) -> Stream {
        match sort {
            CatalogSort::Popular => Stream::Top,
            CatalogSort::Featured => Stream::Rating,
            CatalogSort::New => Stream::Year,
        }
    }

    fn catalog(self) -> CinemetaCatalog {
        match self {
            Stream::Top => CinemetaCatalog::Top,
            Stream::Rating => CinemetaCatalog::ImdbRating,
            Stream::Year => CinemetaCatalog::Year,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct PageKey {
    kind: Kind,
    stream: Stream,
    /// The value of the `genre` extra: a canonical genre, or a year for the `year` stream.
    genre: Option<String>,
    skip: u32,
}

impl PageKey {
    fn path(&self) -> String {
        let kind = cinemeta::segment(self.kind);
        let stream = self.stream.name();
        let mut extras = Vec::new();
        if let Some(genre) = &self.genre {
            extras.push(format!("genre={}", utf8_percent_encode(genre, &VALUE_SET)));
        }
        if self.skip > 0 {
            extras.push(format!("skip={}", self.skip));
        }
        if extras.is_empty() {
            format!("catalog/{kind}/{stream}.json")
        } else {
            format!("catalog/{kind}/{stream}/{}.json", extras.join("&"))
        }
    }

    fn cache_name(&self) -> String {
        let kind = cinemeta::segment(self.kind);
        let stream = self.stream.name();
        let extra = match &self.genre {
            Some(genre) => format!("genre={genre}"),
            None => String::new(),
        };
        let hash = hex16(extra.as_bytes());
        format!("{}/{kind}/{stream}/{hash}/{}.json", store::CATALOGS, self.skip)
    }
}

#[derive(Clone)]
struct LoadedPage {
    page: Arc<ListingPage>,
    stale: bool,
}

type PageLoad = Result<Option<LoadedPage>, Error>;

struct HotPage {
    page: Arc<ListingPage>,
    at: Instant,
}

#[derive(Default)]
pub(crate) struct PageCache {
    hot: HashMap<PageKey, HotPage>,
    order: VecDeque<PageKey>,
    flights: SingleFlight<PageKey, PageLoad>,
}

impl PageCache {
    fn hot_get(&mut self, key: &PageKey) -> Option<Arc<ListingPage>> {
        let hot = self.hot.get(key)?;
        if hot.at.elapsed() >= CATALOG_FRESH_FOR {
            self.hot.remove(key);
            if let Some(at) = self.order.iter().position(|ordered| ordered == key) {
                self.order.remove(at);
            }
            return None;
        }
        if let Some(at) = self.order.iter().position(|ordered| ordered == key) {
            self.order.remove(at);
        }
        self.order.push_back(key.clone());
        Some(hot.page.clone())
    }

    fn hot_put(&mut self, key: PageKey, page: Arc<ListingPage>) {
        if let Some(at) = self.order.iter().position(|ordered| *ordered == key) {
            self.order.remove(at);
        } else {
            while self.hot.len() >= HOT_PAGES {
                let Some(oldest) = self.order.pop_front() else { break };
                self.hot.remove(&oldest);
            }
        }
        self.order.push_back(key.clone());
        self.hot.insert(key, HotPage { page, at: Instant::now() });
    }
}

fn lock_cache(cache: &Mutex<PageCache>) -> MutexGuard<'_, PageCache> {
    cache.lock().unwrap_or_else(|e| e.into_inner())
}

impl Catalog {
    pub async fn browse(&self, request: &BrowseRequest) -> Result<CatalogPage, Error> {
        let started = Instant::now();
        let result = self.browse_page(request).await;
        let sort = sort_metric(request.sort);
        match &result {
            Ok(page) => {
                let state = if page.truncated {
                    Some(if page.items.is_empty() {
                        CatalogBrowseEmptyState::TruncatedEmpty
                    } else {
                        CatalogBrowseEmptyState::TruncatedNonempty
                    })
                } else if page.items.is_empty() {
                    Some(if page.next_cursor.is_some() {
                        CatalogBrowseEmptyState::EmptyWithCursor
                    } else {
                        CatalogBrowseEmptyState::EmptyEnd
                    })
                } else {
                    None
                };
                if let Some(state) = state {
                    metrics::catalog_browse_empty_state(sort, state);
                }
                let outcome = if page.offline {
                    CatalogBrowseOutcome::Offline
                } else if page.stale {
                    CatalogBrowseOutcome::Stale
                } else if page.truncated {
                    CatalogBrowseOutcome::Truncated
                } else {
                    CatalogBrowseOutcome::Ok
                };
                metrics::catalog_browse(sort, outcome, started.elapsed().as_secs_f64());
            }
            Err(error) if error.code != ErrorCode::Usage => {
                metrics::catalog_browse(sort, CatalogBrowseOutcome::FetchFailed, started.elapsed().as_secs_f64());
            }
            Err(_) => {}
        }
        result
    }

    async fn browse_page(&self, request: &BrowseRequest) -> Result<CatalogPage, Error> {
        let plan = plan(request)?;
        let (mut streams, mut pages) = match &request.cursor {
            Some(text) => decode_cursor(text, &plan)?,
            None => (initial_streams(&plan), 0),
        };
        let mut pages_scanned = 0u32;
        let mut truncated = false;
        let mut stale = false;
        let mut loaded: Vec<Option<Arc<ListingPage>>> = vec![None; streams.len()];
        let mut prefetched: HashMap<PageKey, PageLoad> = HashMap::new();
        let mut lookahead = vec![false; streams.len()];
        let mut out: Vec<CatalogItem> = Vec::new();
        let mut seen: HashSet<TitleId> = HashSet::new();
        let mut scanned_rows = 0usize;

        loop {
            if out.len() >= PAGE_SIZE || scanned_rows >= SCAN_ROWS_PER_REQUEST {
                break;
            }
            if streams.iter().all(|stream| stream.done) {
                break;
            }
            let mut need: Vec<(usize, PageKey)> = Vec::new();
            for index in 0..streams.len() {
                if streams[index].done {
                    loaded[index] = None;
                    lookahead[index] = false;
                    continue;
                }
                if loaded[index].is_some() {
                    continue;
                }
                let key = page_key(&plan, &streams[index]);
                if prefetched.contains_key(&key) {
                    if streams[index].offset == 0 && pages >= MAX_SCANNED_PAGES {
                        let kind = streams[index].kind;
                        streams[index].done = true;
                        streams[index].skip = 0;
                        streams[index].offset = 0;
                        lookahead[index] = false;
                        truncated = true;
                        metrics::catalog_stream_end(cinemeta_kind(kind), CatalogStreamEnd::PageCap);
                        continue;
                    }
                    if streams[index].offset == 0 {
                        pages += 1;
                    }
                    let result = prefetched.remove(&key).expect("checked above");
                    if use_page_result(index, result, &mut streams, &mut loaded, &mut stale)? {
                        pages_scanned += 1;
                    }
                    lookahead[index] = false;
                    continue;
                }
                if streams[index].offset == 0 && pages >= MAX_SCANNED_PAGES {
                    let kind = streams[index].kind;
                    streams[index].done = true;
                    streams[index].skip = 0;
                    streams[index].offset = 0;
                    lookahead[index] = false;
                    truncated = true;
                    metrics::catalog_stream_end(cinemeta_kind(kind), CatalogStreamEnd::PageCap);
                    continue;
                }
                if streams[index].offset == 0 {
                    pages += 1;
                }
                need.push((index, key));
            }

            let mut fetch: Vec<(PageKey, Option<usize>)> =
                need.iter().map(|(index, key)| (key.clone(), Some(*index))).collect();
            if self.online {
                let bases: Vec<PageKey> = (0..streams.len())
                    .filter(|&index| lookahead[index] && !streams[index].done && loaded[index].is_none())
                    .map(|index| page_key(&plan, &streams[index]))
                    .collect();
                let remaining_rows = SCAN_ROWS_PER_REQUEST - scanned_rows;
                let page_budget = remaining_rows
                    .div_ceil(SOURCE_PAGE as usize)
                    .min(MAX_SCANNED_PAGES.saturating_sub(pages) as usize + 1);
                let mut remaining_pages = page_budget.saturating_sub(fetch.len());
                for step in 0..MAX_SCANNED_PAGES as usize {
                    if remaining_pages == 0 {
                        break;
                    }
                    for base in &bases {
                        if remaining_pages == 0 {
                            break;
                        }
                        let Some(skip) = base.skip.checked_add(step as u32 * SOURCE_PAGE) else { continue };
                        if skip >= MAX_SCANNED_PAGES * SOURCE_PAGE {
                            continue;
                        }
                        let key = PageKey { skip, ..base.clone() };
                        if prefetched.contains_key(&key) || fetch.iter().any(|(existing, _)| *existing == key) {
                            continue;
                        }
                        fetch.push((key, None));
                        remaining_pages -= 1;
                    }
                }
            }
            if !fetch.is_empty() {
                let results = join_all(fetch.into_iter().map(|(key, owner)| async move {
                    let result = self.load_page(key.clone()).await;
                    (key, owner, result)
                }))
                .await;
                for (key, owner, result) in results {
                    if let Some(index) = owner {
                        lookahead[index] = false;
                        if use_page_result(index, result, &mut streams, &mut loaded, &mut stale)? {
                            pages_scanned += 1;
                        }
                    } else if self.online {
                        prefetched.entry(key).or_insert(result);
                    }
                }
            }

            let mut consumed = false;
            for index in 0..streams.len() {
                if out.len() >= PAGE_SIZE || scanned_rows >= SCAN_ROWS_PER_REQUEST {
                    break;
                }
                if streams[index].done {
                    continue;
                }
                let Some(page) = loaded[index].clone() else { continue };
                let has_more = page.more_follows();
                if (streams[index].offset as usize) >= page.items.len() {
                    advance_stream(&mut streams[index], has_more, &plan, self.online);
                    loaded[index] = None;
                    consumed = true;
                    continue;
                }
                let row = page.items[streams[index].offset as usize].clone();
                let source_year = streams[index].year;
                let full_page_from_start = streams[index].offset == 0 && has_more;
                streams[index].offset += 1;
                scanned_rows += 1;
                consumed = true;
                if (streams[index].offset as usize) >= page.items.len() {
                    advance_stream(&mut streams[index], has_more, &plan, self.online);
                    loaded[index] = None;
                }
                if let Some(reason) = filter_drop(&plan, streams[index].kind, &row, source_year) {
                    metrics::catalog_filter_row(reason);
                } else if !seen.insert(row.card.id.clone()) {
                    metrics::catalog_filter_row(CatalogFilterReason::DuplicateId);
                } else {
                    out.push(CatalogItem { card: row.card.clone(), genres: row.genres.clone() });
                }
                if full_page_from_start && out.len() < PAGE_SIZE && scanned_rows < SCAN_ROWS_PER_REQUEST && self.online
                {
                    lookahead[index] = true;
                }
            }
            if !consumed && !loaded.iter().any(Option::is_some) {
                break;
            }
        }

        if pages >= MAX_SCANNED_PAGES {
            for stream in streams.iter_mut().filter(|stream| !stream.done && stream.offset == 0) {
                metrics::catalog_stream_end(cinemeta_kind(stream.kind), CatalogStreamEnd::PageCap);
                stream.done = true;
                stream.skip = 0;
                stream.offset = 0;
                truncated = true;
            }
        }
        let active = streams.iter().any(|stream| !stream.done);
        let next_cursor = if active && !truncated {
            Some(encode_cursor(&Cursor { v: 1, q: plan.q.clone(), streams: streams.clone(), pages, truncated: false }))
        } else {
            None
        };
        metrics::catalog_browse_stats(sort_metric(plan.sort), pages_scanned, out.len());
        Ok(CatalogPage { items: out, next_cursor, offline: !self.online, stale, truncated })
    }

    async fn load_page(&self, key: PageKey) -> PageLoad {
        let cache_name = key.cache_name();
        let hot = {
            let mut cache = lock_cache(&self.catalog_cache);
            cache.hot_get(&key)
        };
        if let Some(page) = hot {
            let expired = self.store.age(&cache_name).await.is_some_and(|age| age >= CATALOG_FRESH_FOR);
            if !expired {
                metrics::catalog_cache(CatalogCacheEvent::MemoryHit);
                return Ok(Some(LoadedPage { page, stale: false }));
            }
        }
        let shared = {
            let mut cache = lock_cache(&self.catalog_cache);
            if let Some(shared) = cache.flights.join(&key) {
                metrics::catalog_cache(CatalogCacheEvent::SingleFlightJoined);
                shared
            } else {
                let key_for_load = key.clone();
                let key_for_finish = key.clone();
                let http = self.catalog_http.detached();
                let store = self.store.clone();
                let permits = self.catalog_permits.clone();
                let online = self.online;
                let base = self.cinemeta.clone();
                let allowed = self.catalog_from.clone();
                let flights = self.catalog_cache.clone();
                cache.flights.start(key, MAX_FLIGHTS, move |id| {
                    async move {
                        let result = load_uncached(key_for_load, http, store, permits, online, base, allowed).await;
                        let mut cache = lock_cache(&flights);
                        if cache.flights.finish(&key_for_finish, id)
                            && let Ok(Some(LoadedPage { page, stale: false })) = &result
                        {
                            cache.hot_put(key_for_finish, page.clone());
                        }
                        result
                    }
                    .boxed()
                })
            }
        };
        let result = shared.await;
        if let Ok(Some(loaded)) = &result {
            self.remember_listings(&loaded.page.items);
        }
        result
    }
}

async fn load_uncached(
    key: PageKey,
    http: Http,
    store: Arc<Store>,
    permits: Arc<Semaphore>,
    online: bool,
    base: Url,
    allowed: super::Allowed,
) -> PageLoad {
    let name = key.cache_name();
    let cached = match store.get(&name).await {
        Some(kept) => match serde_json::from_slice::<ListingPage>(&kept.bytes) {
            Ok(page) => Some((kept.age(), Arc::new(page))),
            Err(_) => {
                metrics::cache_io_failure(CacheKind::CatalogPages, CacheOperation::DecodeCorrupt);
                None
            }
        },
        None => None,
    };
    if let Some((age, page)) = &cached
        && *age < CATALOG_FRESH_FOR
    {
        metrics::catalog_cache(CatalogCacheEvent::DiskHit);
        return Ok(Some(LoadedPage { page: page.clone(), stale: false }));
    }
    if !online {
        return Ok(cached
            .map(|(_, page)| {
                metrics::catalog_cache(CatalogCacheEvent::DiskHit);
                LoadedPage { page, stale: false }
            })
            .or_else(|| {
                metrics::catalog_cache(CatalogCacheEvent::OfflineMiss);
                None
            }));
    }
    metrics::catalog_cache(CatalogCacheEvent::Miss);
    let path = key.path();
    let url = match base.join(&path) {
        Ok(url) => url,
        Err(error) => return Err(failed(FetchError::Connect(error.to_string()))),
    };
    if !allowed.allows(&url) {
        return Err(failed(FetchError::Connect("the catalog address is not a host catalogs are fetched from".into())));
    }
    match fetch_page(&http, &permits, url, key.kind, key.stream).await {
        Ok(page) => {
            let page = Arc::new(page);
            if let Ok(bytes) = serde_json::to_vec(&*page) {
                store.put(&name, &bytes).await;
                let remaining = store.trim(store::CATALOGS, CATALOG_BUDGET).await;
                metrics::catalog_cache_bytes(remaining);
            }
            Ok(Some(LoadedPage { page, stale: false }))
        }
        Err(error) => match cached {
            Some((_, page)) => {
                metrics::catalog_cache(CatalogCacheEvent::StaleServed);
                Ok(Some(LoadedPage { page, stale: true }))
            }
            None => Err(failed(error)),
        },
    }
}

async fn fetch_page(
    http: &Http,
    permits: &Semaphore,
    url: Url,
    kind: Kind,
    stream: Stream,
) -> Result<ListingPage, FetchError> {
    let wait_started = Instant::now();
    let permit = permits.acquire().await;
    metrics::catalog_permit_wait(wait_started.elapsed().as_secs_f64());
    let _permit = permit.map_err(|_| FetchError::Connect("the catalog stopped fetching".into()))?;
    let catalog = stream.catalog();
    let started = Instant::now();
    let deadline = started + LOOKUP_WITHIN;
    let body = match http.get(&url, LARGEST_LISTING, deadline).await {
        Ok(body) => body,
        Err(error) => {
            metrics::cinemeta_request(
                CinemetaEndpoint::Catalog,
                catalog,
                fetch_outcome(&error),
                started.elapsed().as_secs_f64(),
            );
            return Err(error);
        }
    };
    metrics::cinemeta_response_bytes(CinemetaEndpoint::Catalog, catalog, body.len());
    match cinemeta::page(&body, kind) {
        Ok(page) => {
            metrics::cinemeta_request(
                CinemetaEndpoint::Catalog,
                catalog,
                CinemetaOutcome::Ok,
                started.elapsed().as_secs_f64(),
            );
            Ok(page)
        }
        Err(error) => {
            let error = FetchError::Decode(error.to_string());
            metrics::cinemeta_request(
                CinemetaEndpoint::Catalog,
                catalog,
                CinemetaOutcome::ParseError,
                started.elapsed().as_secs_f64(),
            );
            Err(error)
        }
    }
}

fn use_page_result(
    index: usize,
    result: PageLoad,
    streams: &mut [StreamCursor],
    loaded: &mut [Option<Arc<ListingPage>>],
    stale: &mut bool,
) -> Result<bool, Error> {
    match result? {
        Some(page) => {
            if page.stale {
                *stale = true;
            }
            if u32::from(streams[index].offset) > SOURCE_PAGE {
                return Err(rejected(CatalogValidation::CursorOffset));
            }
            loaded[index] = Some(page.page);
            Ok(true)
        }
        None => {
            metrics::catalog_stream_end(cinemeta_kind(streams[index].kind), CatalogStreamEnd::OfflineMiss);
            streams[index].done = true;
            streams[index].skip = 0;
            streams[index].offset = 0;
            loaded[index] = None;
            Ok(false)
        }
    }
}

fn plan(request: &BrowseRequest) -> Result<Plan, Error> {
    let kinds = match request.kind {
        CatalogType::All => vec![Kind::Film, Kind::Series],
        CatalogType::Movies => vec![Kind::Film],
        CatalogType::Shows => vec![Kind::Series],
    };
    let genre = match &request.genre {
        Some(raw) => Some(
            canonical_genre(raw)
                .ok_or_else(|| {
                    metrics::catalog_validation_error(CatalogValidation::Filter);
                    Error::new(ErrorCode::Usage, format!("{raw} is not an approved genre"))
                        .with_hint(format!("use one of: {}", GENRES.join(", ")))
                })?
                .to_string(),
        ),
        None => None,
    };
    let current = current_year();
    let year = match request.year {
        Some(year) if (OLDEST_YEAR..=current).contains(&year) => Some(year),
        Some(year) => {
            metrics::catalog_validation_error(CatalogValidation::Filter);
            return Err(Error::new(
                ErrorCode::Usage,
                format!("year {year} is not a year from {OLDEST_YEAR} to {current}"),
            )
            .with_hint(format!("use a year from {OLDEST_YEAR} to {current}")));
        }
        None => None,
    };
    let min_rating = match request.min_rating {
        Some(rating) if !rating.is_finite() || !(0.0..=10.0).contains(&rating) => {
            metrics::catalog_validation_error(CatalogValidation::Filter);
            return Err(Error::new(ErrorCode::Usage, format!("rating {rating} is not a number from 0 to 10"))
                .with_hint("use a number from 0 to 10"));
        }
        Some(0.0) => None,
        rating => rating,
    };
    let q = query_hash(request.kind, request.sort, genre.as_deref(), year, min_rating);
    Ok(Plan { kinds, sort: request.sort, genre, year, min_rating, q })
}

fn sort_metric(sort: CatalogSort) -> CatalogBrowseSort {
    match sort {
        CatalogSort::Popular => CatalogBrowseSort::Popular,
        CatalogSort::Featured => CatalogBrowseSort::Featured,
        CatalogSort::New => CatalogBrowseSort::New,
    }
}

struct Plan {
    kinds: Vec<Kind>,
    sort: CatalogSort,
    genre: Option<String>,
    year: Option<u16>,
    min_rating: Option<f32>,
    q: String,
}

fn query_hash(
    kind: CatalogType,
    sort: CatalogSort,
    genre: Option<&str>,
    year: Option<u16>,
    min_rating: Option<f32>,
) -> String {
    let kind = match kind {
        CatalogType::All => "all",
        CatalogType::Movies => "movies",
        CatalogType::Shows => "shows",
    };
    let sort = match sort {
        CatalogSort::Popular => "popular",
        CatalogSort::Featured => "featured",
        CatalogSort::New => "new",
    };
    let genre = genre.unwrap_or("-");
    let year = year.map(|year| year.to_string()).unwrap_or_else(|| "-".into());
    let rating = min_rating.map(|rating| format!("{:08x}", rating.to_bits())).unwrap_or_else(|| "-".into());
    hex16(format!("{kind}|{sort}|{genre}|{year}|{rating}").as_bytes())
}

fn year_range(kind: Kind, current: u16) -> (u16, u16) {
    match kind {
        Kind::Film => (OLDEST_YEAR, current),
        Kind::Series => (SERIES_OLDEST_YEAR, current),
    }
}

fn initial_streams(plan: &Plan) -> Vec<StreamCursor> {
    let current = current_year();
    plan.kinds
        .iter()
        .map(|&kind| {
            let source_year = match plan.sort {
                CatalogSort::New => plan.year.or(Some(current)),
                _ => None,
            };
            let valid = match (plan.sort, source_year) {
                (CatalogSort::New, Some(year)) => {
                    let (min, max) = year_range(kind, current);
                    (min..=max).contains(&year)
                }
                (CatalogSort::New, None) => false,
                _ => true,
            };
            if !valid {
                metrics::catalog_stream_end(cinemeta_kind(kind), CatalogStreamEnd::ManifestMin);
            }
            StreamCursor {
                kind,
                year: if plan.sort == CatalogSort::New { source_year.filter(|_| valid) } else { None },
                skip: 0,
                offset: 0,
                done: !valid,
            }
        })
        .collect()
}

fn page_key(plan: &Plan, stream: &StreamCursor) -> PageKey {
    let genre = match plan.sort {
        CatalogSort::New => stream.year.map(|year| year.to_string()),
        _ => plan.genre.clone(),
    };
    PageKey { kind: stream.kind, stream: Stream::of(plan.sort), genre, skip: stream.skip }
}

fn advance_stream(stream: &mut StreamCursor, has_more: bool, plan: &Plan, online: bool) {
    if has_more {
        stream.skip += SOURCE_PAGE;
        stream.offset = 0;
        return;
    }
    if plan.sort == CatalogSort::New
        && plan.year.is_none()
        && let Some(year) = stream.year
    {
        let (min, _) = year_range(stream.kind, current_year());
        if year > min {
            stream.year = Some(year - 1);
            stream.skip = 0;
            stream.offset = 0;
            metrics::catalog_year_rollover(cinemeta_kind(stream.kind));
            return;
        }
        stream.done = true;
        stream.skip = 0;
        stream.offset = 0;
        let reason = if online { CatalogStreamEnd::ManifestMin } else { CatalogStreamEnd::CacheOnly };
        metrics::catalog_stream_end(cinemeta_kind(stream.kind), reason);
        return;
    }
    stream.done = true;
    stream.skip = 0;
    stream.offset = 0;
    let reason = if online { CatalogStreamEnd::NoHasMore } else { CatalogStreamEnd::CacheOnly };
    metrics::catalog_stream_end(cinemeta_kind(stream.kind), reason);
}

fn filter_drop(plan: &Plan, kind: Kind, item: &ListingItem, source_year: Option<u16>) -> Option<CatalogFilterReason> {
    if item.card.kind != kind {
        return Some(CatalogFilterReason::KindMismatch);
    }
    if let Some(genre) = &plan.genre
        && !item.genres.iter().any(|listed| listed.eq_ignore_ascii_case(genre))
    {
        return Some(CatalogFilterReason::Genre);
    }
    let wanted_year = match plan.sort {
        CatalogSort::New => source_year,
        _ => plan.year,
    };
    if let Some(year) = wanted_year
        && release_year(item) != Some(year)
    {
        return Some(CatalogFilterReason::Year);
    }
    if let Some(min) = plan.min_rating
        && !item.card.rating.is_some_and(|rating| rating >= min)
    {
        return Some(CatalogFilterReason::Rating);
    }
    None
}

fn cinemeta_kind(kind: Kind) -> torrential_core::metrics::CinemetaKind {
    match kind {
        Kind::Film => torrential_core::metrics::CinemetaKind::Movie,
        Kind::Series => torrential_core::metrics::CinemetaKind::Series,
    }
}

fn release_year(item: &ListingItem) -> Option<u16> {
    if let Some(released) = item.released
        && let Ok(at) = time::OffsetDateTime::from_unix_timestamp(released)
    {
        let year = at.year();
        if (0..=i32::from(u16::MAX)).contains(&year) {
            return Some(year as u16);
        }
    }
    item.card.year
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    v: u8,
    q: String,
    streams: Vec<StreamCursor>,
    pages: u32,
    truncated: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StreamCursor {
    kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    year: Option<u16>,
    skip: u32,
    offset: u8,
    done: bool,
}

fn decode_cursor(text: &str, plan: &Plan) -> Result<(Vec<StreamCursor>, u32), Error> {
    if text.len() > MAX_CURSOR_BYTES {
        return Err(rejected(CatalogValidation::CursorSize));
    }
    let bytes = base64url_decode(text).ok_or_else(|| rejected(CatalogValidation::CursorFormat))?;
    let cursor: Cursor = serde_json::from_slice(&bytes).map_err(|_| rejected(CatalogValidation::CursorFormat))?;
    if cursor.v != 1 || cursor.truncated {
        return Err(rejected(CatalogValidation::CursorFormat));
    }
    if cursor.q != plan.q {
        return Err(rejected(CatalogValidation::CursorQuery));
    }
    if cursor.pages == 0 || cursor.streams.len() != plan.kinds.len() {
        return Err(rejected(CatalogValidation::CursorFormat));
    }
    if cursor.pages > MAX_SCANNED_PAGES {
        return Err(rejected(CatalogValidation::CursorBounds));
    }
    let current = current_year();
    for (stream, &kind) in cursor.streams.iter().zip(&plan.kinds) {
        if stream.kind != kind {
            return Err(rejected(CatalogValidation::CursorQuery));
        }
        if stream.skip % SOURCE_PAGE != 0
            || stream.skip >= MAX_SCANNED_PAGES * SOURCE_PAGE
            || (stream.done && (stream.skip != 0 || stream.offset != 0))
        {
            return Err(rejected(CatalogValidation::CursorBounds));
        }
        if !stream.done && stream.offset as u32 > SOURCE_PAGE {
            return Err(rejected(CatalogValidation::CursorOffset));
        }
        if plan.sort == CatalogSort::New {
            let (min, max) = year_range(kind, current);
            match (stream.year, plan.year) {
                (Some(year), Some(wanted)) => {
                    if year != wanted || !(min..=max).contains(&year) {
                        return Err(rejected(CatalogValidation::CursorYear));
                    }
                }
                (Some(year), None) => {
                    if !(min..=max).contains(&year) {
                        return Err(rejected(CatalogValidation::CursorYear));
                    }
                }
                (None, Some(wanted)) => {
                    if !stream.done || (min..=max).contains(&wanted) {
                        return Err(rejected(CatalogValidation::CursorYear));
                    }
                }
                (None, None) => return Err(rejected(CatalogValidation::CursorYear)),
            }
        }
    }
    Ok((cursor.streams, cursor.pages))
}

fn encode_cursor(cursor: &Cursor) -> String {
    let json = serde_json::to_vec(cursor).expect("a cursor is JSON");
    base64url_encode(&json)
}

fn rejected(reason: CatalogValidation) -> Error {
    metrics::catalog_validation_error(reason);
    Error::new(ErrorCode::Usage, "the cursor is not one this engine gave for these filters")
        .with_hint("start over without a cursor")
}

fn failed(error: FetchError) -> Error {
    Error::new(ErrorCode::FetchFailed, format!("cannot list the Cinemeta catalog: {}", crate::fetch_reason(error)))
        .with_hint("try again in a moment")
}

fn hex16(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn base64url_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = u32::from(chunk.get(1).copied().unwrap_or(0));
        let third = u32::from(chunk.get(2).copied().unwrap_or(0));
        let joined = (first << 16) | (second << 8) | third;
        out.push(BASE64URL[((joined >> 18) & 63) as usize] as char);
        out.push(BASE64URL[((joined >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(BASE64URL[((joined >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(BASE64URL[(joined & 63) as usize] as char);
        }
    }
    out
}

fn base64url_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut accumulator = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((accumulator >> bits) as u8);
            accumulator &= (1 << bits) - 1;
        }
    }
    if bits >= 6 || accumulator != 0 {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_url_builder_orders_and_encodes_the_extras() {
        let key =
            |kind, stream, genre: Option<&str>, skip| PageKey { kind, stream, genre: genre.map(str::to_string), skip };
        assert_eq!(key(Kind::Film, Stream::Top, None, 0).path(), "catalog/movie/top.json");
        assert_eq!(
            key(Kind::Film, Stream::Top, Some("Sci-Fi"), 50).path(),
            "catalog/movie/top/genre=Sci-Fi&skip=50.json"
        );
        assert_eq!(
            key(Kind::Film, Stream::Rating, Some("Action"), 0).path(),
            "catalog/movie/imdbRating/genre=Action.json"
        );
        assert_eq!(
            key(Kind::Series, Stream::Year, Some("2024"), 50).path(),
            "catalog/series/year/genre=2024&skip=50.json"
        );
        assert_eq!(key(Kind::Film, Stream::Top, None, 50).path(), "catalog/movie/top/skip=50.json");
    }

    #[test]
    fn urlsafe_base64_round_trips_without_padding() {
        for bytes in [&b""[..], b"a", b"ab", b"abc", b"abcd", &[0xff; 17]] {
            let encoded = base64url_encode(bytes);
            assert!(!encoded.contains(['=', '+', '/']), "{encoded}");
            assert_eq!(base64url_decode(&encoded).as_deref(), Some(bytes));
        }
        assert_eq!(base64url_decode("a"), None);
        assert_eq!(base64url_decode("ab"), None, "non-zero padding bits are refused");
        assert_eq!(base64url_decode("aA"), Some(vec![b'h']));
    }

    #[test]
    fn the_approved_genre_list_is_ordered_and_canonicalized() {
        assert_eq!(GENRES.len(), 19);
        assert_eq!(canonical_genre("sci-fi"), Some("Sci-Fi"));
        assert_eq!(canonical_genre("Western"), Some("Western"));
        assert_eq!(canonical_genre("Reality-TV"), None);
        assert_eq!(canonical_genre("Talk-Show"), None);
        assert_eq!(canonical_genre("Game-Show"), None);
    }
}
