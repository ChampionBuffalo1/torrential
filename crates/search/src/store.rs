//! Where search keeps what it fetched between processes: files in a folder, or a map in memory.
//! Each item has a name such as `titles/tt0063350.json` or `files/<identifier>.json`, and the time it
//! was last written or used.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use torrential_core::metrics::{self, CacheKind, CacheOperation};

/// The folder of each title's details, kept as Cinemeta answered them.
pub const TITLES: &str = "titles";
/// The folder of each anime's other names, as a JSON list.
pub const ALIASES: &str = "aliases";
/// The folder of the languages each title was made in, as a JSON list of codes.
pub const LANGUAGES: &str = "languages";
/// The folder of pictures, and of the misses remembered for a day.
pub const PICTURES: &str = "pictures";
/// The folder of Cinemeta catalog source pages.
pub const CATALOGS: &str = "catalogs";

/// How long an item is used as kept, before it is fetched again.
pub const FRESH_FOR: Duration = Duration::from_secs(24 * 60 * 60);

pub enum Store {
    Disk(PathBuf),
    Memory(Mutex<HashMap<String, Kept>>),
}

#[derive(Clone)]
pub struct Kept {
    pub bytes: Arc<Vec<u8>>,
    /// When it was written, or for a picture when it was last served.
    pub at: SystemTime,
}

impl Kept {
    /// How long ago it was written. A time in the future reads as long ago, so a skewed clock
    /// never keeps an item fresh.
    pub fn age(&self) -> Duration {
        SystemTime::now().duration_since(self.at).unwrap_or(Duration::MAX)
    }
}

const TMP: &str = ".tmp";

impl Store {
    pub fn new(dir: Option<PathBuf>) -> Store {
        dir.map_or_else(|| Store::Memory(Mutex::default()), Store::Disk)
    }

    pub async fn get(&self, name: &str) -> Option<Kept> {
        match self {
            Store::Disk(dir) => {
                let path = dir.join(name);
                let meta = match tokio::fs::metadata(&path).await {
                    Ok(meta) => meta,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
                    Err(_) => {
                        fail(name, CacheOperation::Read);
                        return None;
                    }
                };
                let at = match meta.modified() {
                    Ok(at) => at,
                    Err(_) => {
                        fail(name, CacheOperation::Read);
                        return None;
                    }
                };
                match tokio::fs::read(&path).await {
                    Ok(bytes) => Some(Kept { bytes: Arc::new(bytes), at }),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(_) => {
                        fail(name, CacheOperation::Read);
                        None
                    }
                }
            }
            Store::Memory(items) => lock(items).get(name).cloned(),
        }
    }

    /// Writes all of `bytes` or nothing, so a reader never sees half an item. False when nothing
    /// was written.
    pub async fn put(&self, name: &str, bytes: &[u8]) -> bool {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        match self {
            Store::Disk(dir) => {
                let path = dir.join(name);
                let Some(folder) = path.parent() else {
                    fail(name, CacheOperation::Write);
                    return false;
                };
                let n = NEXT.fetch_add(1, Ordering::Relaxed);
                let tmp = dir.join(format!("{name}.{}.{n}{TMP}", std::process::id()));
                let written = async {
                    tokio::fs::create_dir_all(folder).await?;
                    tokio::fs::write(&tmp, bytes).await?;
                    tokio::fs::rename(&tmp, &path).await
                };
                let written = written.await.is_ok();
                if !written {
                    fail(name, CacheOperation::Write);
                    let _ = tokio::fs::remove_file(&tmp).await;
                }
                written
            }
            Store::Memory(items) => {
                lock(items).insert(name.to_string(), Kept { bytes: Arc::new(bytes.to_vec()), at: SystemTime::now() });
                true
            }
        }
    }

    /// How long ago `name` was written, without reading its bytes.
    pub async fn age(&self, name: &str) -> Option<Duration> {
        match self {
            Store::Disk(dir) => {
                let path = dir.join(name);
                let meta = match tokio::fs::metadata(&path).await {
                    Ok(meta) => meta,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
                    Err(_) => {
                        fail(name, CacheOperation::Read);
                        return None;
                    }
                };
                match meta.modified() {
                    Ok(at) => SystemTime::now().duration_since(at).ok(),
                    Err(_) => {
                        fail(name, CacheOperation::Read);
                        None
                    }
                }
            }
            Store::Memory(items) => lock(items).get(name).map(Kept::age),
        }
    }

    /// Marks `name` used now, so trimming keeps it longer.
    pub async fn touch(&self, name: &str) {
        match self {
            Store::Disk(dir) => {
                let path = dir.join(name);
                let result = tokio::task::spawn_blocking(move || {
                    std::fs::File::options().write(true).open(path)?.set_modified(SystemTime::now())
                })
                .await;
                if !matches!(result, Ok(Ok(()))) {
                    fail(name, CacheOperation::Touch);
                }
            }
            Store::Memory(items) => {
                if let Some(kept) = lock(items).get_mut(name) {
                    kept.at = SystemTime::now();
                }
            }
        }
    }

    /// Removes the least recently used items in `folder` until the rest take at most `budget` bytes,
    /// and answers how many bytes remain.
    pub async fn trim(&self, folder: &str, budget: u64) -> u64 {
        match self {
            Store::Disk(dir) => {
                let dir = dir.join(folder);
                let result = tokio::task::spawn_blocking(move || {
                    let mut items = Vec::new();
                    match collect_files(&dir, &mut items) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            return std::io::Result::Ok((0, false));
                        }
                        Err(error) => return Err(error),
                    }
                    let (removed, remaining) = oldest_over(items, budget);
                    std::io::Result::Ok(remove_trimmed(removed, remaining))
                })
                .await;
                match result {
                    Ok(Ok((remaining, failed))) => {
                        if failed {
                            fail(folder, CacheOperation::Trim);
                        }
                        remaining
                    }
                    _ => {
                        fail(folder, CacheOperation::Trim);
                        0
                    }
                }
            }
            Store::Memory(items) => {
                let mut items = lock(items);
                let prefix = format!("{folder}/");
                let listed = items.iter().filter(|(name, _)| name.starts_with(&prefix));
                let listed = listed.map(|(name, kept)| (kept.at, kept.bytes.len() as u64, name.clone())).collect();
                let (removed, remaining) = oldest_over(listed, budget);
                for (name, _) in removed {
                    items.remove(&name);
                }
                remaining
            }
        }
    }
}

fn cache_kind(name: &str) -> Option<CacheKind> {
    match name.split('/').next()? {
        "catalogs" => Some(CacheKind::CatalogPages),
        "titles" => Some(CacheKind::Titles),
        "pictures" => Some(CacheKind::Pictures),
        "files" => Some(CacheKind::ArchiveFiles),
        _ => None,
    }
}

fn fail(name: &str, operation: CacheOperation) {
    if let Some(cache) = cache_kind(name) {
        metrics::cache_io_failure(cache, operation);
    }
}

fn collect_files(dir: &std::path::Path, items: &mut Vec<(SystemTime, u64, PathBuf)>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.is_dir() {
            collect_files(&entry.path(), items)?;
        } else if meta.is_file() && !entry.file_name().to_string_lossy().ends_with(TMP) {
            items.push((meta.modified()?, meta.len(), entry.path()));
        }
    }
    Ok(())
}

/// The items to remove, oldest first with their sizes, so the rest take at most `budget` bytes,
/// and the bytes left.
fn oldest_over<T>(mut items: Vec<(SystemTime, u64, T)>, budget: u64) -> (Vec<(T, u64)>, u64) {
    let mut total: u64 = items.iter().map(|(_, size, _)| size).sum();
    items.sort_by_key(|(at, _, _)| *at);
    let mut removed = Vec::new();
    for (_, size, item) in items {
        if total <= budget {
            break;
        }
        total -= size;
        removed.push((item, size));
    }
    (removed, total)
}

/// Removes the trimmed files, counting the bytes of any that could not be removed. A file another
/// trim removed first is already gone and counts as a success.
fn remove_trimmed(removed: Vec<(PathBuf, u64)>, mut remaining: u64) -> (u64, bool) {
    let mut failed = false;
    for (path, size) in removed {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                failed = true;
                remaining += size;
            }
        }
    }
    (remaining, failed)
}

fn lock(items: &Mutex<HashMap<String, Kept>>) -> std::sync::MutexGuard<'_, HashMap<String, Kept>> {
    items.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    async fn trimmed(store: &Store) -> Vec<(String, bool)> {
        let names = ["pictures/old", "pictures/used", "pictures/new", "titles/old"];
        for name in names {
            store.put(name, &[0; 10]).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        store.touch("pictures/used").await;
        store.trim("pictures", 10).await;
        let mut kept = Vec::new();
        for name in names {
            kept.push((name.to_string(), store.get(name).await.is_some()));
        }
        kept
    }

    #[tokio::test]
    async fn trimming_drops_the_least_recently_used_until_under_budget() {
        let expected =
            [("pictures/old", false), ("pictures/used", true), ("pictures/new", false), ("titles/old", true)];
        let expected: Vec<(String, bool)> = expected.map(|(name, kept)| (name.to_string(), kept)).into();
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("torrential-store-{}-{nanos}", std::process::id()));
        assert_eq!(trimmed(&Store::new(Some(dir.clone()))).await, expected, "on disk");
        assert_eq!(trimmed(&Store::new(None)).await, expected, "in memory");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_file_removed_by_another_trim_is_skipped_and_a_failed_removal_keeps_its_bytes() {
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("torrential-store-remove-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let present = dir.join("present");
        let missing = dir.join("missing");
        let stuck = dir.join("stuck");
        std::fs::write(&present, b"present").unwrap();
        std::fs::create_dir(&stuck).unwrap();
        let (remaining, failed) = remove_trimmed(vec![(missing, 10), (present, 7), (stuck, 5)], 3);
        assert_eq!((remaining, failed), (8, true), "the missing file did not fail and the directory stayed counted");
        assert!(!dir.join("present").exists(), "removal continued past the missing file");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn trimming_a_folder_reaches_files_in_nested_folders() {
        for store in {
            let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("torrential-store-nested-{}-{nanos}", std::process::id()));
            [Store::new(Some(dir.clone())), Store::new(None)]
        } {
            for name in ["catalogs/movie/top/aa/0.json", "catalogs/movie/top/bb/0.json"] {
                store.put(name, &[0; 10]).await;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            store.trim("catalogs", 10).await;
            assert!(store.get("catalogs/movie/top/aa/0.json").await.is_none());
            assert!(store.get("catalogs/movie/top/bb/0.json").await.is_some());
        }
    }
}
