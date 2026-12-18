//! Counts a swarm as it is now: its trackers' scrape (BEP 15 over UDP, BEP 48 over HTTP), else the
//! peers the DHT knows.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeSet, HashMap};
use std::hash::{BuildHasher, Hasher};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use futures_util::FutureExt;
use futures_util::StreamExt;
use futures_util::future::{BoxFuture, Shared};
use futures_util::stream::FuturesUnordered;
use percent_encoding::{NON_ALPHANUMERIC, percent_encode};
use tokio::net::UdpSocket;
use tokio::sync::watch;
use torrential_core::metrics::{self, LiveKind, LiveOutcome, TrackerOutcome, TrackerProtocol};
use torrential_core::{Live, TorrentId};
use url::Url;

use crate::http::{Http, public};
use crate::metainfo::scraped;

/// Looks up the peers of a torrent on the DHT. `None` when the DHT is not running.
pub type Dht = Arc<dyn Fn(TorrentId) -> BoxFuture<'static, Option<u32>> + Send + Sync>;

/// How long a check waits for trackers and the DHT.
const WITHIN: Duration = Duration::from_secs(4);
/// How long a check waits for the other trackers once one has answered.
const MORE_TRACKERS: Duration = Duration::from_millis(500);
const KEPT_FOR: Duration = Duration::from_secs(60 * 60);
/// A check nothing answered is tried again sooner, since the network may be back.
const UNREACHABLE_FOR: Duration = Duration::from_secs(5 * 60);
const MOST_KEPT: usize = 4096;
/// Trackers asked per torrent.
pub(crate) const MOST_TRACKERS: usize = 8;
/// Reliable public trackers, asked first.
const GOOD_TRACKERS: [&str; 3] = ["tracker.opentrackr.org", "tracker.torrent.eu.org", "tracker.dler.org"];
/// Hosts that no longer answer, left out.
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

type Check = Shared<BoxFuture<'static, Live>>;

pub(crate) struct Checks {
    /// How many of the top candidates a search checks. 0 checks none.
    pub top: usize,
    http: Option<Http>,
    dht: RwLock<Option<Dht>>,
    kept: Mutex<HashMap<TorrentId, (Instant, Check)>>,
    /// Bumped each time a check lands.
    landed: watch::Sender<u64>,
    #[cfg(test)]
    started: Mutex<Vec<(TorrentId, Vec<String>)>>,
}

impl Checks {
    pub fn new(top: usize, http: Http) -> Checks {
        Checks { top, http: Some(http), ..Checks::off() }
    }

    pub fn off() -> Checks {
        Checks {
            top: 0,
            http: None,
            dht: RwLock::default(),
            kept: Mutex::default(),
            landed: watch::channel(0u64).0,
            #[cfg(test)]
            started: Mutex::default(),
        }
    }

    /// A receiver whose value changes each time a check lands.
    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.landed.subscribe()
    }

    /// What is known of a check of `id` now.
    pub(crate) fn state(&self, id: TorrentId) -> CheckState {
        let kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, check)) = kept.get(&id) {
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
        if self.top == 0 || self.http.is_none() { CheckState::Uncheckable } else { CheckState::Unchecked }
    }

    pub fn set_dht(&self, dht: Dht) {
        *self.dht.write().unwrap_or_else(|e| e.into_inner()) = Some(dht);
    }

    /// The count taken of `id` lately, once it is in.
    pub fn known(&self, id: TorrentId) -> Option<Live> {
        let kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let (at, check) = kept.get(&id)?;
        check.peek().copied().filter(|live| at.elapsed() < kept_for(*live))
    }

    /// The count of `id` on its way, if one is.
    pub fn counting(&self, id: TorrentId) -> Option<Check> {
        let kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        kept.get(&id).map(|(_, check)| check).filter(|check| check.peek().is_none()).cloned()
    }

    /// Starts counting `id`'s swarm through `trackers` unless a count is in or on its way.
    pub fn start(&self, id: TorrentId, trackers: &[String]) {
        let Some(http) = self.http.as_ref() else { return };
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, check)) = kept.get(&id)
            && check.peek().is_none_or(|live| at.elapsed() < kept_for(*live))
        {
            return;
        }
        if kept.len() >= MOST_KEPT {
            kept.retain(|_, (at, check)| check.peek().is_some_and(|live| at.elapsed() < kept_for(*live)));
        }
        let dht = self.dht.read().unwrap_or_else(|e| e.into_inner()).clone();
        let trackers = trackers.to_vec();
        #[cfg(test)]
        self.started.lock().unwrap_or_else(|e| e.into_inner()).push((id, trackers.clone()));
        let task = tokio::spawn(count(http.detached(), dht, id, trackers));
        let check = task.map(|joined| joined.unwrap_or(Live::Unreachable)).boxed().shared();
        kept.insert(id, (Instant::now(), check.clone()));
        let landed = self.landed.clone();
        tokio::spawn(async move {
            let _ = check.await;
            landed.send_modify(|seen| *seen = seen.wrapping_add(1));
        });
    }

    #[cfg(test)]
    pub(crate) fn started(&self) -> Vec<(TorrentId, Vec<String>)> {
        self.started.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    #[cfg(test)]
    pub fn taken(&self, id: TorrentId, live: Live) {
        let check = futures_util::future::ready(live).boxed().shared();
        let _ = check.clone().now_or_never();
        self.kept.lock().unwrap().insert(id, (Instant::now(), check));
        self.landed.send_modify(|seen| *seen = seen.wrapping_add(1));
    }
}

fn kept_for(live: Live) -> Duration {
    if live == Live::Unreachable { UNREACHABLE_FOR } else { KEPT_FOR }
}

/// The most seeders any of `trackers` reports for `id`, else what the DHT knows, by [`WITHIN`].
async fn count(http: Http, dht: Option<Dht>, id: TorrentId, trackers: Vec<String>) -> Live {
    let started = tokio::time::Instant::now();
    let deadline = started + WITHIN;
    let trackers = order_trackers(trackers.iter());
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

fn tracker_live_outcome(answer: Option<(u32, u32)>, timed_out: bool) -> LiveOutcome {
    match answer {
        Some((seeders, _)) if seeders > 0 => LiveOutcome::PositiveTrackers,
        Some((_, leechers)) if leechers > 0 => LiveOutcome::ZeroWithLeechers,
        Some(_) => LiveOutcome::Unreachable,
        None if timed_out => LiveOutcome::Timeout,
        None => LiveOutcome::Unreachable,
    }
}

/// The trackers' best answer, taken [`MORE_TRACKERS`] after one shows the swarm, or the DHT's
/// peers when no tracker does. A `(0, 0)` answer means the tracker does not know the hash, so it
/// is no evidence: it neither starts the window nor beats the DHT. If every tracker answers
/// `(0, 0)` and the DHT has no peers, the answer stays `Trackers { 0, 0 }`, which is unknown
/// rather than a dead swarm.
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
                        if scraped.is_none() {
                            until = until.min(tokio::time::Instant::now() + MORE_TRACKERS);
                        }
                        scraped = scraped.max(Some((seeders, leechers)));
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
    let started = tokio::time::Instant::now();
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
    let elapsed = started.elapsed();
    let timed_out = tokio::time::Instant::now() >= deadline;
    let outcome = match answer {
        Some((seeders, _)) if seeders > 0 => TrackerOutcome::Positive,
        Some((_, leechers)) if leechers > 0 => TrackerOutcome::ZeroWithLeechers,
        Some(_) => TrackerOutcome::Zero,
        None if timed_out => TrackerOutcome::Timeout,
        None => TrackerOutcome::Unreachable,
    };
    metrics::tracker_scrape(protocol, outcome);
    metrics::live_check(LiveKind::Tracker, tracker_live_outcome(answer, timed_out), elapsed.as_secs_f64());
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
        assert_eq!(took, Duration::from_millis(700));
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
        let (live, took) = timed(vec![(100, Some((0, 5)))], after(700, Some(6))).await;
        assert_eq!(live, Live::Trackers { seeders: 0, leechers: 5 });
        assert_eq!(took, Duration::from_millis(100));
    }

    #[tokio::test(start_paused = true)]
    async fn a_positive_answer_beats_leechers_without_seeders() {
        let never = std::future::pending();
        let (live, took) = timed(vec![(100, Some((0, 5))), (400, Some((8, 2))), (3000, None)], never).await;
        assert_eq!(live, Live::Trackers { seeders: 8, leechers: 2 });
        assert_eq!(took, Duration::from_millis(600));
    }
}
