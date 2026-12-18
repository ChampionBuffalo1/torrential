use std::sync::Arc;

use tokio::sync::mpsc;
use torrential_core::{Error, HexPrefix, Profile, Release, ReleaseId, SearchQuery};
pub use torrential_search::{CheckPriority, CheckStates, Fetched, Progress, SavedLink, Snapshot};
use torrential_search::{Search, SearchConfig};

use super::BoxFuture;

pub type RankFor = Arc<dyn Fn() -> Profile + Send + Sync>;

pub trait SearchPort: Send + Sync {
    /// Searches every source, sending `progress` as each answers. A caller that does not watch
    /// passes a sender whose receiver is gone.
    fn search_stream<'a>(
        &'a self,
        query: SearchQuery,
        rank_for: RankFor,
        progress: mpsc::UnboundedSender<Progress>,
        priority: CheckPriority,
    ) -> BoxFuture<'a, Result<Snapshot, Error>>;
    fn fetch_torrent(&self, url: String) -> BoxFuture<'_, Result<Fetched, Error>>;
    fn find(&self, prefix: &HexPrefix) -> Vec<Release>;
    fn torrent_url(&self, release: &Release) -> Result<Option<String>, Error>;
    fn saved_link(&self, id: &ReleaseId) -> Option<SavedLink>;
    fn restore(&self, saved: Vec<(Release, Option<SavedLink>)>);
    /// Whether every source that listed a release is a known private tracker.
    fn known_private(&self, _sources: &[String]) -> bool {
        false
    }
    /// Counts swarms on the DHT through `dht`. A made-up search counts none.
    fn set_dht(&self, _dht: torrential_search::Dht) {}
    /// Searches the indexers `config` names from now on. A made-up search has none to change.
    fn reconfigure(&self, _config: &SearchConfig) -> Result<(), Error> {
        Ok(())
    }
}

impl SearchPort for Search {
    fn search_stream<'a>(
        &'a self,
        query: SearchQuery,
        rank_for: RankFor,
        progress: mpsc::UnboundedSender<Progress>,
        priority: CheckPriority,
    ) -> BoxFuture<'a, Result<Snapshot, Error>> {
        Box::pin(async move {
            self.search_with_checks_for(
                &query,
                move || rank_for.as_ref()(),
                move |update| {
                    let _ = progress.send(update);
                },
                priority,
            )
            .await
        })
    }

    fn fetch_torrent(&self, url: String) -> BoxFuture<'_, Result<Fetched, Error>> {
        Box::pin(async move { Search::fetch_torrent(self, &url).await })
    }

    fn find(&self, prefix: &HexPrefix) -> Vec<Release> {
        self.cache().find(prefix)
    }

    fn torrent_url(&self, release: &Release) -> Result<Option<String>, Error> {
        Search::torrent_url(self, release)
    }

    fn saved_link(&self, id: &ReleaseId) -> Option<SavedLink> {
        self.cache().saved_link(id)
    }

    fn restore(&self, saved: Vec<(Release, Option<SavedLink>)>) {
        self.cache().restore(saved);
    }

    fn known_private(&self, sources: &[String]) -> bool {
        Search::known_private(self, sources)
    }

    fn reconfigure(&self, config: &SearchConfig) -> Result<(), Error> {
        Search::reconfigure(self, config)
    }

    fn set_dht(&self, dht: torrential_search::Dht) {
        Search::set_dht(self, dht);
    }
}
