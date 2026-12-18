use std::collections::HashMap;
use std::hash::Hash;

use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use tokio::task::AbortHandle;

pub(crate) type FlightFuture<V> = Shared<BoxFuture<'static, V>>;

/// One shared future per key, each driven by its own abortable task. The id of a
/// flight tells its maker whether it is still the running flight for its key.
pub(crate) struct SingleFlight<K, V: 'static> {
    flights: HashMap<K, Flight<V>>,
    next: u64,
}

struct Flight<V: 'static> {
    id: u64,
    shared: FlightFuture<V>,
    abort: AbortHandle,
}

impl<K, V: 'static> Default for SingleFlight<K, V> {
    fn default() -> Self {
        SingleFlight { flights: HashMap::new(), next: 0 }
    }
}

impl<K, V: 'static> Drop for SingleFlight<K, V> {
    fn drop(&mut self) {
        for (_, flight) in self.flights.drain() {
            flight.abort.abort();
        }
    }
}

impl<K, V> SingleFlight<K, V>
where
    K: Clone + Eq + Hash,
    V: Clone + Send + Sync + 'static,
{
    /// The running flight for `key`, if one is already started.
    pub(crate) fn join(&self, key: &K) -> Option<FlightFuture<V>> {
        self.flights.get(key).map(|flight| flight.shared.clone())
    }

    /// Removes `key`'s flight when it is still `id`, returning whether it was.
    pub(crate) fn finish(&mut self, key: &K, id: u64) -> bool {
        if self.flights.get(key).is_some_and(|flight| flight.id == id) {
            self.flights.remove(key);
            true
        } else {
            false
        }
    }

    /// Starts `make(id)` as the flight for `key`, aborting the oldest flight when
    /// there are already `max`. The maker receives the flight's id to check with
    /// [`finish`](Self::finish) when it completes.
    pub(crate) fn start<F>(&mut self, key: K, max: usize, make: F) -> FlightFuture<V>
    where
        F: FnOnce(u64) -> BoxFuture<'static, V>,
    {
        self.next += 1;
        let id = self.next;
        let shared = make(id).shared();
        let task = tokio::spawn({
            let shared = shared.clone();
            async move { shared.await }
        });
        if !self.flights.contains_key(&key)
            && self.flights.len() >= max
            && let Some(oldest) = self.flights.iter().min_by_key(|(_, flight)| flight.id).map(|(key, _)| key.clone())
            && let Some(old) = self.flights.remove(&oldest)
        {
            old.abort.abort();
        }
        if let Some(old) = self.flights.insert(key, Flight { id, shared: shared.clone(), abort: task.abort_handle() }) {
            old.abort.abort();
        }
        shared
    }
}
