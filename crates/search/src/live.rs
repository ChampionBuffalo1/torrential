//! Counts a swarm as it is now: its trackers' scrape (BEP 15 over UDP, BEP 48 over HTTP), else the
//! peers the DHT knows.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use futures_util::FutureExt;
use futures_util::StreamExt;
use futures_util::future::{BoxFuture, Shared};
use futures_util::stream::FuturesUnordered;
use percent_encoding::{NON_ALPHANUMERIC, percent_encode};
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tokio::task::AbortHandle;
use torrential_core::metrics::{
    self, LiveKind, LiveOutcome, LivePriority, LiveQueueEvent, TrackerOutcome, TrackerProtocol,
};
use torrential_core::{Live, ReleaseId, TorrentId};
use url::Url;

use crate::http::{Http, public};
use crate::metainfo::scraped;

/// Looks up the peers of a torrent on the DHT. `None` when the DHT is not running.
///
/// libtorrent's session API has no BEP 33 scrape lookup, so the count is distinct peers, not
/// seeders.
pub type Dht = Arc<dyn Fn(TorrentId) -> BoxFuture<'static, Option<u32>> + Send + Sync>;

/// How long a check waits for trackers and the DHT.
pub(crate) const WITHIN: Duration = Duration::from_secs(4);
/// How long a check waits for better answers once a strong tracker answer is in.
const MORE_TRACKERS: Duration = Duration::from_millis(500);
/// Tracker seeders that let a check stop early after a quiet window instead of waiting for every
/// slow tracker.
const STRONG_ENOUGH: u32 = 20;
const KEPT_FOR: Duration = Duration::from_secs(60 * 60);
/// A check nothing answered is tried again sooner, since the network may be back.
const UNREACHABLE_FOR: Duration = Duration::from_secs(5 * 60);
const MOST_KEPT: usize = 4096;
/// Trackers asked per torrent.
pub(crate) const MOST_TRACKERS: usize = 8;
/// Reliable public trackers, asked first.
const GOOD_TRACKERS: [&str; 3] = ["tracker.opentrackr.org", "tracker.torrent.eu.org", "tracker.dler.org"];
/// Hosts that no longer answer. Indexers still list them in their own answers (knaben, nyaa).
const DEAD_TRACKERS: [&str; 7] = [
    "exodus.desync",
    "glotorrents",
    "p4p.arenabg",
    "popcorn-tracker",
    "torrent.gresille",
    "tracker.coppersurfer",
    "tracker.internetwarriors",
];

/// Trackers in scrape and magnet order: good public hosts, then UDP before HTTP(S), each in the
/// order their sources listed them. Dead hosts are dropped and repeats removed.
pub(crate) fn order_trackers<'a>(trackers: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut ordered = Vec::new();
    for tracker in trackers {
        let host = tracker_host(tracker);
        if DEAD_TRACKERS.iter().any(|dead| host.contains(*dead)) || !seen.insert(tracker_key(tracker)) {
            continue;
        }
        ordered.push(tracker.clone());
    }
    ordered.sort_by_key(|tracker| {
        let host = tracker_host(tracker);
        let good = GOOD_TRACKERS.iter().position(|good| host.as_str() == *good).unwrap_or(GOOD_TRACKERS.len());
        let udp = if tracker.trim().to_ascii_lowercase().starts_with("udp://") { 0 } else { 1 };
        (good, udp)
    });
    ordered
}

fn tracker_host(tracker: &str) -> String {
    let raw = tracker.trim();
    url::Url::parse(raw)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_else(|| raw.to_ascii_lowercase())
}

fn tracker_key(tracker: &str) -> String {
    let raw = tracker.trim();
    let Ok(mut url) = url::Url::parse(raw) else { return raw.to_ascii_lowercase() };
    if let Some(host) = url.host_str().map(str::to_ascii_lowercase) {
        let _ = url.set_host(Some(&host));
    }
    let mut key = url.to_string();
    if url.query().is_none() && url.fragment().is_none() {
        while key.ends_with('/') {
            key.pop();
        }
    }
    key
}

/// What is known of one shown release's live check.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CheckState {
    /// Checks are on, but this release has not been chosen for one.
    Unchecked,
    /// Chosen for a check, waiting for a slot.
    Queued,
    /// A check is running.
    Counting,
    /// A check answered with trackers or DHT peers.
    Positive,
    /// A check answered and neither trackers nor the DHT answered.
    Unreachable,
    /// A cached check is older than its lifetime.
    Expired,
    /// Not checked by design: lawful, private, a locator without a hash, or checks off.
    Uncheckable,
}

impl CheckState {
    /// A check that has finished or is not needed.
    pub fn settled(self) -> bool {
        matches!(self, Self::Positive | Self::Unreachable | Self::Uncheckable)
    }

    /// A check that is queued or running.
    pub fn in_flight(self) -> bool {
        matches!(self, Self::Queued | Self::Counting)
    }
}

/// What is known of one shown release's live check and whether its evidence can be trusted.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CheckInfo {
    pub state: CheckState,
    /// Lawful, known-private, checks off, or a fresh non-unreachable live result.
    pub verified: bool,
    /// Every checkable release was unreachable, so the indexer counts stand as a fallback.
    pub network_down: bool,
}

/// Whether a live answer is real evidence: a tracker that knows the hash, or DHT peers. A tracker
/// `(0, 0)` and an empty DHT are no evidence.
fn live_evidence(live: Live) -> bool {
    match live {
        Live::Trackers { seeders, leechers } => seeders > 0 || leechers > 0,
        Live::Dht { peers } => peers > 0,
        Live::Unreachable => false,
    }
}

impl CheckInfo {
    /// What is known of a release whose live answer is `live`. `trusted` is whether its source
    /// already makes the evidence trusted without a check, such as lawful, private, public
    /// domain, or checks off; `network_down` is whether every checkable release was unreachable.
    pub fn from_live(state: CheckState, live: Option<Live>, trusted: bool, network_down: bool) -> Self {
        Self { state, verified: trusted || live.is_some_and(live_evidence), network_down }
    }

    pub fn settled(self) -> bool {
        self.state.settled()
    }

    pub fn in_flight(self) -> bool {
        self.state.in_flight()
    }
}

/// Who is waiting for a check. A play's top candidate goes ahead of its other candidates, which
/// go ahead of prefetch and then background search work.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum CheckPriority {
    Play,
    Prefetch,
    Background,
}

impl CheckPriority {
    fn metric(self) -> LivePriority {
        match self {
            Self::Play => LivePriority::Play,
            Self::Prefetch => LivePriority::Prefetch,
            Self::Background => LivePriority::Background,
        }
    }
}

/// Checks running at once across every search in the engine. Each opens at most [`MOST_TRACKERS`]
/// tracker sockets and one DHT lookup.
const MAX_ACTIVE_CHECKS: usize = 4;
/// Queued checks older than this are dropped instead of starting late.
const QUEUED_FOR: Duration = Duration::from_secs(60);

type Check = Shared<BoxFuture<'static, Live>>;

/// Counts live checks keep in memory only, so every engine restart starts without them.
pub(crate) struct Checks {
    /// How many of the top candidates a generic search checks. 0 checks none.
    pub top: usize,
    shared: Arc<Pool>,
    #[cfg(test)]
    started: Mutex<Vec<(TorrentId, Vec<String>)>>,
}

struct Pool {
    http: Option<Http>,
    dht: RwLock<Option<Dht>>,
    state: Mutex<Schedule>,
    /// Bumped each time a check lands.
    landed: watch::Sender<u64>,
}

#[derive(Default)]
struct Schedule {
    kept: HashMap<TorrentId, (Instant, Check)>,
    queued: VecDeque<Waiting>,
    /// Running checks, by token, so shutdown stops them.
    active: HashMap<u64, (TorrentId, AbortHandle)>,
    /// The bitrate-scaled swarm bucket each release last ranked in, for hysteresis.
    buckets: HashMap<ReleaseId, u8>,
    next_token: u64,
    next_seq: u64,
    stopped: bool,
}

struct Waiting {
    id: TorrentId,
    trackers: Vec<String>,
    priority: CheckPriority,
    rank: u16,
    at: Instant,
    seq: u64,
}

impl Pool {
    fn lock(&self) -> MutexGuard<'_, Schedule> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Checks {
    pub fn new(top: usize, http: Http) -> Checks {
        let mut checks = Checks::off();
        checks.top = top;
        checks.shared = Arc::new(Pool::new(Some(http)));
        checks
    }

    pub fn off() -> Checks {
        Checks {
            top: 0,
            shared: Arc::new(Pool::new(None)),
            #[cfg(test)]
            started: Mutex::default(),
        }
    }

    /// Checks are on and can answer.
    pub(crate) fn enabled(&self) -> bool {
        self.top > 0 && self.shared.http.is_some()
    }

    /// A receiver whose value changes each time a check lands.
    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.shared.landed.subscribe()
    }

    /// What is known of a check of `id` now.
    pub(crate) fn state(&self, id: TorrentId) -> CheckState {
        let state = self.shared.lock();
        if state.queued.iter().any(|waiting| waiting.id == id) {
            return CheckState::Queued;
        }
        if let Some((at, check)) = state.kept.get(&id) {
            return match check.peek() {
                None => CheckState::Counting,
                Some(live) if at.elapsed() < kept_for(*live) => {
                    if *live == Live::Unreachable {
                        CheckState::Unreachable
                    } else {
                        CheckState::Positive
                    }
                }
                Some(_) => CheckState::Expired,
            };
        }
        if self.enabled() { CheckState::Unchecked } else { CheckState::Uncheckable }
    }

    pub fn set_dht(&self, dht: Dht) {
        *self.shared.dht.write().unwrap_or_else(|e| e.into_inner()) = Some(dht);
    }

    /// The count taken of `id` lately, once it is in.
    pub fn known(&self, id: TorrentId) -> Option<Live> {
        let state = self.shared.lock();
        let (at, check) = state.kept.get(&id)?;
        check.peek().copied().filter(|live| at.elapsed() < kept_for(*live))
    }

    /// The swarm bucket `id` last ranked in, for hysteresis at a bucket edge.
    pub(crate) fn bucket(&self, id: ReleaseId) -> Option<u8> {
        self.shared.lock().buckets.get(&id).copied()
    }

    pub(crate) fn remember_bucket(&self, id: ReleaseId, bucket: u8) {
        let mut state = self.shared.lock();
        if state.buckets.len() >= MOST_KEPT && !state.buckets.contains_key(&id) {
            state.buckets.clear();
        }
        state.buckets.insert(id, bucket);
    }

    /// Forgets a release's cached live count and its bucket after it stalled or failed, so the
    /// next search checks it again instead of trusting a stale positive count.
    pub(crate) fn forget(&self, id: ReleaseId) {
        let mut state = self.shared.lock();
        state.buckets.remove(&id);
        let ReleaseId::Torrent(torrent) = id else { return };
        state.kept.remove(&torrent);
        if let Some(position) = state.queued.iter().position(|waiting| waiting.id == torrent)
            && let Some(dropped) = state.queued.remove(position)
        {
            metrics::live_check_queue(LiveQueueEvent::Dropped, dropped.priority.metric());
        }
        let token = state.active.iter().find_map(|(token, (waiting, _))| (*waiting == torrent).then_some(*token));
        if let Some(token) = token
            && let Some((_, abort)) = state.active.remove(&token)
        {
            abort.abort();
        }
    }

    /// Queues counting `id`'s swarm through `trackers` unless a count is in or on its way. A
    /// running or queued check at a better priority is kept, and a queued one moves up.
    pub fn start(&self, id: TorrentId, trackers: &[String], priority: CheckPriority, rank: u16) {
        if !self.enabled() {
            return;
        }
        let mut state = self.shared.lock();
        if state.stopped {
            return;
        }
        if let Some((at, check)) = state.kept.get(&id)
            && check.peek().is_none_or(|live| at.elapsed() < kept_for(*live))
        {
            return;
        }
        if let Some(waiting) = state.queued.iter_mut().find(|waiting| waiting.id == id) {
            if (priority, rank) < (waiting.priority, waiting.rank) {
                waiting.priority = priority;
                waiting.rank = rank;
            }
            return;
        }
        if state.kept.len() >= MOST_KEPT {
            state.kept.retain(|_, (at, check)| check.peek().is_some_and(|live| at.elapsed() < kept_for(*live)));
        }
        #[cfg(test)]
        self.started.lock().unwrap_or_else(|e| e.into_inner()).push((id, trackers.to_vec()));
        let seq = state.next_seq;
        state.next_seq = state.next_seq.wrapping_add(1);
        state.queued.push_back(Waiting { id, trackers: trackers.to_vec(), priority, rank, at: Instant::now(), seq });
        metrics::live_check_queue(LiveQueueEvent::Queued, priority.metric());
        pump(&self.shared, &mut *state);
    }

    #[cfg(test)]
    pub(crate) fn started(&self) -> Vec<(TorrentId, Vec<String>)> {
        self.started.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    #[cfg(test)]
    pub fn taken(&self, id: TorrentId, live: Live) {
        let check = futures_util::future::ready(live).boxed().shared();
        let _ = check.clone().now_or_never();
        let mut state = self.shared.lock();
        state.queued.retain(|waiting| waiting.id != id);
        state.kept.insert(id, (Instant::now(), check));
        self.shared.landed.send_modify(|seen| *seen = seen.wrapping_add(1));
    }

    #[cfg(test)]
    pub fn age(&self, id: TorrentId, by: Duration) {
        let mut state = self.shared.lock();
        if let Some((at, _)) = state.kept.get_mut(&id) {
            *at = at.checked_sub(by).unwrap_or(*at);
        }
    }
}

impl Pool {
    fn new(http: Option<Http>) -> Pool {
        Pool { http, dht: RwLock::default(), state: Mutex::default(), landed: watch::channel(0u64).0 }
    }
}

impl Drop for Checks {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.stopped = true;
        state.queued.clear();
        for (_, (_, abort)) in state.active.drain() {
            abort.abort();
        }
    }
}

/// Starts queued checks in priority order while there is room, dropping any that waited too long.
fn pump(shared: &Arc<Pool>, state: &mut Schedule) {
    if state.stopped {
        state.queued.clear();
        return;
    }
    let now = Instant::now();
    while let Some(position) = state.queued.iter().position(|waiting| now.duration_since(waiting.at) >= QUEUED_FOR) {
        if let Some(dropped) = state.queued.remove(position) {
            metrics::live_check_queue(LiveQueueEvent::Dropped, dropped.priority.metric());
        }
    }
    while state.active.len() < MAX_ACTIVE_CHECKS {
        let Some(position) = state
            .queued
            .iter()
            .enumerate()
            .min_by_key(|(_, waiting)| (waiting.priority, waiting.rank, waiting.seq))
            .map(|(position, _)| position)
        else {
            break;
        };
        let Some(waiting) = state.queued.remove(position) else { break };
        let Some(http) = shared.http.as_ref() else { break };
        let dht = shared.dht.read().unwrap_or_else(|e| e.into_inner()).clone();
        let task = tokio::spawn(count(http.detached(), dht, waiting.id, waiting.trackers));
        let abort = task.abort_handle();
        let check = task.map(|joined| joined.unwrap_or(Live::Unreachable)).boxed().shared();
        let token = state.next_token;
        state.next_token = state.next_token.wrapping_add(1);
        state.active.insert(token, (waiting.id, abort));
        state.kept.insert(waiting.id, (Instant::now(), check.clone()));
        let shared = shared.clone();
        tokio::spawn(async move {
            let _ = check.await;
            shared.landed.send_modify(|seen| *seen = seen.wrapping_add(1));
            let mut state = shared.lock();
            state.active.remove(&token);
            pump(&shared, &mut *state);
        });
    }
}

fn kept_for(live: Live) -> Duration {
    if live == Live::Unreachable { UNREACHABLE_FOR } else { KEPT_FOR }
}

/// The most seeders any of `trackers` reports for `id`, else what the DHT knows, by [`WITHIN`].
async fn count(http: Http, dht: Option<Dht>, id: TorrentId, trackers: Vec<String>) -> Live {
    let started = tokio::time::Instant::now();
    let deadline = started + WITHIN;
    let scrapes = trackers.iter().take(MOST_TRACKERS).map(|tracker| scrape(&http, tracker, id, deadline)).collect();
    let peers = async {
        match dht {
            Some(dht) => {
                let began = tokio::time::Instant::now();
                let found = dht(id).await;
                let elapsed = began.elapsed();
                let timed_out = tokio::time::Instant::now() >= deadline;
                let outcome = match found {
                    Some(_) => LiveOutcome::Dht,
                    None if timed_out => LiveOutcome::Timeout,
                    None => LiveOutcome::Unreachable,
                };
                metrics::live_check(LiveKind::Dht, outcome, elapsed.as_secs_f64());
                if let Some(peers) = found {
                    metrics::dht_peers(peers);
                }
                found
            }
            None => None,
        }
    };
    let live = settled(scrapes, peers, deadline).await;
    let elapsed = started.elapsed();
    let timed_out = tokio::time::Instant::now() >= deadline;
    metrics::live_check(LiveKind::Combined, live_outcome(live, timed_out), elapsed.as_secs_f64());
    live
}

fn live_outcome(live: Live, timed_out: bool) -> LiveOutcome {
    match live {
        Live::Trackers { seeders, .. } if seeders > 0 => LiveOutcome::PositiveTrackers,
        Live::Trackers { leechers, .. } if leechers > 0 => LiveOutcome::ZeroWithLeechers,
        Live::Trackers { .. } => {
            if timed_out {
                LiveOutcome::Timeout
            } else {
                LiveOutcome::Unreachable
            }
        }
        Live::Dht { .. } => LiveOutcome::Dht,
        Live::Unreachable => {
            if timed_out {
                LiveOutcome::Timeout
            } else {
                LiveOutcome::Unreachable
            }
        }
    }
}

/// The trackers' best answer, taken [`MORE_TRACKERS`] after the last strong positive one, or the
/// DHT's peers when no tracker does. A weak or zero answer does not stop the wait for a better
/// tracker; only a strong positive answer starts the quiet window. A `(0, 0)` answer means the
/// tracker does not know the hash, so it is no evidence: it neither starts the window nor beats
/// the DHT. If every tracker answers `(0, 0)` and the DHT has no peers, the answer stays
/// `Trackers { 0, 0 }`, which is unknown rather than a dead swarm.
async fn settled(
    mut scrapes: FuturesUnordered<impl Future<Output = Option<(u32, u32)>>>,
    peers: impl Future<Output = Option<u32>>,
    deadline: tokio::time::Instant,
) -> Live {
    let mut peers = std::pin::pin!(peers);
    let (mut scraped, mut looked_up) = (None, None);
    let mut answered = false;
    let mut until = deadline;
    while !(scrapes.is_empty() && (scraped.is_some() || looked_up.is_some())) {
        tokio::select! {
            Some(answer) = scrapes.next(), if !scrapes.is_empty() => {
                if let Some((seeders, leechers)) = answer {
                    answered = true;
                    if seeders == 0 && leechers == 0 {
                        metrics::tracker_zero_suppressed();
                    }
                    if seeders > 0 || leechers > 0 {
                        scraped = scraped.max(Some((seeders, leechers)));
                        if scraped.is_some_and(|(seeders, _)| seeders >= STRONG_ENOUGH) {
                            until = (tokio::time::Instant::now() + MORE_TRACKERS).min(deadline);
                        }
                    }
                }
            }
            found = &mut peers, if looked_up.is_none() => looked_up = Some(found),
            () = tokio::time::sleep_until(until) => break,
        }
    }
    match (scraped, looked_up.flatten()) {
        (Some((seeders, leechers)), _) => Live::Trackers { seeders, leechers },
        (None, Some(peers)) => Live::Dht { peers },
        (None, None) if answered => Live::Trackers { seeders: 0, leechers: 0 },
        (None, None) => Live::Unreachable,
    }
}

async fn scrape(http: &Http, tracker: &str, id: TorrentId, deadline: tokio::time::Instant) -> Option<(u32, u32)> {
    let Ok(url) = Url::parse(tracker) else { return None };
    let protocol = match url.scheme() {
        "udp" => TrackerProtocol::Udp,
        "http" | "https" => TrackerProtocol::Http,
        _ => return None,
    };
    let answer = match protocol {
        TrackerProtocol::Udp => tokio::time::timeout_at(deadline, udp(&url, id.as_bytes())).await.ok().flatten(),
        TrackerProtocol::Http => match scrape_url(&url, id.as_bytes()) {
            Some(url) => match http.get(&url, 64 << 10, deadline).await {
                Ok(body) => scraped(&body, id.as_bytes()),
                Err(_) => None,
            },
            None => None,
        },
    };
    let timed_out = tokio::time::Instant::now() >= deadline;
    let outcome = match answer {
        Some((seeders, _)) if seeders > 0 => TrackerOutcome::Positive,
        Some((_, leechers)) if leechers > 0 => TrackerOutcome::ZeroWithLeechers,
        Some(_) => TrackerOutcome::Zero,
        None if timed_out => TrackerOutcome::Timeout,
        None => TrackerOutcome::Unreachable,
    };
    metrics::tracker_scrape(protocol, outcome);
    answer
}

/// The scrape URL of an HTTP tracker, which BEP 48 gives only to an announce URL whose last
/// segment starts with `announce`.
fn scrape_url(announce: &Url, hash: &[u8; 20]) -> Option<Url> {
    let mut url = announce.clone();
    let last = url.path_segments()?.next_back()?.to_string();
    let rest = last.strip_prefix("announce")?;
    url.path_segments_mut().ok()?.pop().push(&format!("scrape{rest}"));
    let hash = percent_encode(hash, NON_ALPHANUMERIC);
    let query = match url.query().filter(|q| !q.is_empty()) {
        Some(q) => format!("{q}&info_hash={hash}"),
        None => format!("info_hash={hash}"),
    };
    url.set_query(Some(&query));
    Some(url)
}

/// Asks a UDP tracker (BEP 15) for `hash`'s seeders and leechers. Only a tracker on the public
/// internet is asked.
async fn udp(url: &Url, hash: &[u8; 20]) -> Option<(u32, u32)> {
    const PROTOCOL: u64 = 0x0417_2710_1980;
    const ATTEMPT: Duration = Duration::from_millis(1500);
    let host = url.host_str()?.trim_start_matches('[').trim_end_matches(']');
    let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host, url.port()?)).await.ok()?.collect();
    let address = *addresses.iter().find(|a| public(a.ip()))?;
    let bind: SocketAddr = if address.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }.parse().ok()?;
    let socket = UdpSocket::bind(bind).await.ok()?;
    socket.connect(address).await.ok()?;

    let ask = async |request: &[u8], action: u32, transaction: u32, length: usize| -> Option<Vec<u8>> {
        let mut buffer = [0u8; 64];
        for _ in 0..2 {
            socket.send(request).await.ok()?;
            let Ok(Ok(read)) = tokio::time::timeout(ATTEMPT, socket.recv(&mut buffer)).await else { continue };
            let reply = &buffer[..read];
            if read >= length && reply[..4] == action.to_be_bytes() && reply[4..8] == transaction.to_be_bytes() {
                return Some(reply.to_vec());
            }
        }
        None
    };
    let transaction = random();
    let connect = [&PROTOCOL.to_be_bytes()[..], &0u32.to_be_bytes(), &transaction.to_be_bytes()].concat();
    let connected = ask(&connect, 0, transaction, 16).await?;
    let transaction = random();
    let request = [&connected[8..16], &2u32.to_be_bytes(), &transaction.to_be_bytes(), &hash[..]].concat();
    let reply = ask(&request, 2, transaction, 20).await?;
    let word = |at: usize| u32::from_be_bytes(reply[at..at + 4].try_into().unwrap_or_default());
    Some((word(8), word(16)))
}

fn random() -> u32 {
    RandomState::new().build_hasher().finish() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_announce_url_scrapes_at_its_scrape_path() {
        let scrape = |announce: &str| scrape_url(&Url::parse(announce).unwrap(), &[0xab; 20]).map(String::from);
        let hash = "%AB".repeat(20);
        assert_eq!(
            scrape("http://tracker.example.org:6969/announce"),
            Some(format!("http://tracker.example.org:6969/scrape?info_hash={hash}"))
        );
        assert_eq!(
            scrape("https://t.example.org/x/announce.php?k=1"),
            Some(format!("https://t.example.org/x/scrape.php?k=1&info_hash={hash}"))
        );
        assert_eq!(scrape("http://t.example.org/a"), None);
    }

    async fn after<T>(ms: u64, value: T) -> T {
        tokio::time::sleep(Duration::from_millis(ms)).await;
        value
    }

    async fn timed(
        scrapes: Vec<(u64, Option<(u32, u32)>)>,
        peers: impl Future<Output = Option<u32>>,
    ) -> (Live, Duration) {
        let started = tokio::time::Instant::now();
        let scrapes = scrapes.into_iter().map(|(ms, answer)| after(ms, answer)).collect();
        let live = settled(scrapes, peers, started + WITHIN).await;
        (live, started.elapsed())
    }

    #[tokio::test(start_paused = true)]
    async fn a_tracker_answer_does_not_wait_for_the_dht() {
        let never = std::future::pending();
        let (live, took) = timed(vec![(200, Some((12, 3))), (400, Some((30, 1))), (3000, None)], never).await;
        assert_eq!(live, Live::Trackers { seeders: 30, leechers: 1 });
        assert_eq!(took, Duration::from_millis(900), "the quiet window runs from the last strong answer");
    }

    #[tokio::test(start_paused = true)]
    async fn tracker_evidence_beats_the_dht() {
        let (live, took) = timed(vec![(100, Some((30, 2))), (3000, None)], after(50, Some(500))).await;
        assert_eq!(live, Live::Trackers { seeders: 30, leechers: 2 });
        assert_eq!(took, Duration::from_millis(600), "a strong tracker answer stops early");
    }

    #[tokio::test(start_paused = true)]
    async fn the_dht_counts_when_no_tracker_answers() {
        let (live, took) = timed(vec![(300, None), (1000, None)], after(2000, Some(9))).await;
        assert_eq!(live, Live::Dht { peers: 9 });
        assert_eq!(took, Duration::from_millis(2000));
    }

    #[tokio::test(start_paused = true)]
    async fn a_check_nothing_answers_ends_at_its_deadline() {
        let (live, took) = timed(vec![(300, None)], std::future::pending()).await;
        assert_eq!(live, Live::Unreachable);
        assert_eq!(took, WITHIN);
    }

    #[tokio::test(start_paused = true)]
    async fn a_zero_answer_does_not_stop_a_later_positive_one() {
        let (live, took) = timed(vec![(100, Some((0, 0))), (700, Some((9, 4)))], std::future::pending()).await;
        assert_eq!(live, Live::Trackers { seeders: 9, leechers: 4 });
        assert_eq!(took, Duration::from_millis(700));
    }

    #[tokio::test(start_paused = true)]
    async fn zeros_everywhere_leave_the_dht_to_answer() {
        let (live, took) = timed(vec![(100, Some((0, 0))), (200, Some((0, 0)))], after(700, Some(6))).await;
        assert_eq!(live, Live::Dht { peers: 6 });
        assert_eq!(took, Duration::from_millis(700));
    }

    #[tokio::test(start_paused = true)]
    async fn zeros_everywhere_without_the_dht_stay_unknown() {
        let (live, took) = timed(vec![(100, Some((0, 0)))], std::future::ready(None)).await;
        assert_eq!(live, Live::Trackers { seeders: 0, leechers: 0 });
        assert_eq!(took, Duration::from_millis(100));
    }

    #[tokio::test(start_paused = true)]
    async fn leechers_without_seeders_are_real_evidence() {
        let (live, took) = timed(vec![(100, Some((0, 5)))], after(50, Some(6))).await;
        assert_eq!(live, Live::Trackers { seeders: 0, leechers: 5 });
        assert_eq!(took, Duration::from_millis(100));
    }

    #[tokio::test(start_paused = true)]
    async fn a_positive_answer_beats_leechers_without_seeders() {
        let never = std::future::pending();
        let (live, took) = timed(vec![(100, Some((0, 5))), (400, Some((8, 2))), (3000, None)], never).await;
        assert_eq!(live, Live::Trackers { seeders: 8, leechers: 2 });
        assert_eq!(took, Duration::from_millis(3000), "a weak answer waits for the slow trackers");
    }

    #[tokio::test]
    async fn a_stale_or_failed_positive_count_is_dropped_and_rechecked() {
        let checks = Checks::new(5, Http::new().unwrap());
        let id = TorrentId::from_bytes([0x5a; 20]);
        let live = Live::Trackers { seeders: 12, leechers: 3 };
        checks.taken(id, live);
        checks.age(id, KEPT_FOR + Duration::from_secs(1));
        assert_eq!(checks.known(id), None);
        assert_eq!(checks.state(id), CheckState::Expired);
        checks.start(id, &[], CheckPriority::Background, 0);
        assert!(checks.started().iter().any(|(seen, _)| *seen == id), "an expired count is checked again");

        checks.taken(id, live);
        checks.forget(ReleaseId::Torrent(id));
        assert_eq!(checks.known(id), None, "a failed torrent drops its positive count");
        assert_eq!(checks.state(id), CheckState::Unchecked);
    }

    #[tokio::test]
    async fn queued_checks_start_in_priority_order() {
        let checks = Checks::new(5, Http::new().unwrap());
        let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel::<TorrentId>();
        let gates: Arc<Mutex<HashMap<TorrentId, Arc<tokio::sync::Notify>>>> = Arc::default();
        let dht: Dht = {
            let started_tx = started_tx.clone();
            let gates = gates.clone();
            Arc::new(move |id: TorrentId| -> BoxFuture<'static, Option<u32>> {
                let _ = started_tx.send(id);
                let gate = gates.lock().unwrap().entry(id).or_default().clone();
                Box::pin(async move {
                    gate.notified().await;
                    None
                })
            })
        };
        checks.set_dht(dht);
        let id = |byte: u8| TorrentId::from_bytes([byte; 20]);
        let blockers: Vec<TorrentId> = (1..=MAX_ACTIVE_CHECKS as u8).map(id).collect();
        for blocker in &blockers {
            checks.start(*blocker, &[], CheckPriority::Background, 0);
        }
        for _ in 0..MAX_ACTIVE_CHECKS {
            tokio::time::timeout(Duration::from_secs(2), started_rx.recv()).await.unwrap().unwrap();
        }
        let (top, other, prefetch, background) = (id(10), id(11), id(12), id(13));
        checks.start(other, &[], CheckPriority::Play, 1);
        checks.start(background, &[], CheckPriority::Background, 254);
        checks.start(prefetch, &[], CheckPriority::Prefetch, 0);
        checks.start(top, &[], CheckPriority::Play, 0);
        for waiting in [top, other, prefetch, background] {
            assert_eq!(checks.state(waiting), CheckState::Queued);
        }
        for (index, expected) in [top, other, prefetch, background].into_iter().enumerate() {
            let gate = gates.lock().unwrap().get(&blockers[index]).unwrap().clone();
            gate.notify_one();
            let started = tokio::time::timeout(Duration::from_secs(2), started_rx.recv()).await.unwrap().unwrap();
            assert_eq!(started, expected, "priority {index}");
        }
    }
}
