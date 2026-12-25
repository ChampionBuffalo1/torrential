use std::path::Path;
use std::time::{Duration, Instant};

use torrential_core::metrics::{self, SeedingEnd};
use torrential_core::{Error, ErrorCode, PieceMap, TorrentId};

use super::super::book::{Intent, JobEntry, Observed, Phase, SeedingMark, Verify};
use super::super::engine_port::{AddSource, AddTorrent, Lifetime};
use super::super::files;
use super::super::metainfo::Metainfo;
use super::super::store::Store;
use super::{Owner, persist};
use crate::config::Seeding;
use crate::disk::Disk;
use crate::log::log;

/// The most jobs that seed at once.
pub const MAX_SEEDING: usize = 5;
/// How long a seed whose files could not be checked waits before trying again.
pub const SEED_RETRY: Duration = Duration::from_secs(30);

pub(super) fn record_end(reason: SeedingEnd, lifetime: Option<Lifetime>) {
    metrics::seeding_ended(reason);
    if let Some(lifetime) = lifetime {
        metrics::seeding_seconds(lifetime.finished_for.as_secs_f64());
    }
}

pub(super) fn lifetime_or_zero(lifetime: Option<Lifetime>) -> Lifetime {
    lifetime.unwrap_or(Lifetime { uploaded: 0, downloaded: 0, finished_for: Duration::ZERO })
}

pub(super) fn limit_reached(limits: &Seeding, lifetime: Lifetime, selected_size: u64) -> Option<SeedingEnd> {
    if limits.time.is_some_and(|time| lifetime.finished_for >= time) {
        return Some(SeedingEnd::Time);
    }
    let base = lifetime.downloaded.max(selected_size);
    if limits.ratio.is_some_and(|ratio| lifetime.uploaded as f64 >= ratio * base as f64) {
        return Some(SeedingEnd::Ratio);
    }
    None
}

enum FilesCheck {
    Ready,
    Missing,
    Wait,
}

impl Owner {
    pub(super) fn finish_mark(&self, job: &JobEntry, selected_size: u64) -> Option<SeedingMark> {
        let limits = self.config.seeding.as_ref()?;
        let lifetime = lifetime_or_zero(job.stats.lifetime);
        limit_reached(limits, lifetime, selected_size).is_none().then_some(SeedingMark::On)
    }

    fn short(id: TorrentId) -> String {
        id.to_hex()[..6].to_string()
    }

    pub(super) fn detach_torrent(&mut self, id: TorrentId) {
        let Some(job) = self.jobs.get_mut(&id) else { return };
        let in_engine = job.observed.in_engine();
        job.observed = Observed::Absent;
        job.seeded = false;
        job.verify = None;
        job.verify_seeding = false;
        job.discard_save = true;
        job.forget_sources();
        self.streams.forget_seed(id);
        if in_engine {
            self.engine.send(id, move |e| e.remove(id));
            self.draining.insert(id);
        }
    }

    pub(super) fn end_seeding(&mut self, id: TorrentId, reason: SeedingEnd) {
        self.finish_seeding(id, reason, None);
    }

    pub(super) fn end_seeding_with_message(&mut self, id: TorrentId, reason: SeedingEnd, message: &str) {
        self.finish_seeding(id, reason, Some(message));
    }

    fn finish_seeding(&mut self, id: TorrentId, reason: SeedingEnd, message: Option<&str>) {
        let lifetime = self.jobs.get(&id).and_then(|job| job.stats.lifetime);
        if let Some(job) = self.jobs.get_mut(&id) {
            job.record.seeding = None;
        }
        persist(&format!("clear the seeding mark of {}", Self::short(id)), self.store.set_seeding(id, None));
        self.detach_torrent(id);
        if let Some(stopping) = &mut self.stopping {
            stopping.waiting.remove(&id);
        }
        for pause in &mut self.pauses {
            pause.waiting.remove(&id);
        }
        record_end(reason, lifetime);
        let message = message.unwrap_or_else(|| reason.as_str());
        log(&format!("{} stopped seeding: {message}", Self::short(id)));
        self.publish(id);
        self.finish_pauses();
    }

    pub(super) fn leave_engine(&mut self, id: TorrentId) {
        let Some(job) = self.jobs.get_mut(&id) else { return };
        if !job.observed.in_engine() {
            return;
        }
        job.observed = Observed::InEngine(Phase::Pausing);
        self.engine.send(id, move |e| e.pause(id));
        self.publish(id);
        self.apply_seed_hold(Instant::now());
    }

    pub(super) fn preempt_excess_seeds(&mut self) {
        let active: Vec<(i64, TorrentId)> = self
            .jobs
            .values()
            .filter(|job| job.seeded && matches!(job.observed, Observed::InEngine(Phase::Seeding | Phase::Checking)))
            .filter_map(|job| match job.record.intent {
                Intent::Done { finished_at } => Some((finished_at, job.id())),
                _ => None,
            })
            .collect();
        if active.len() <= MAX_SEEDING {
            return;
        }
        let oldest =
            active.into_iter().filter(|(_, id)| self.jobs[id].observed == Observed::InEngine(Phase::Seeding)).min();
        if let Some((_, oldest)) = oldest {
            self.leave_engine(oldest);
        }
    }

    fn wait_to_seed(&mut self, id: TorrentId) {
        if let Some(job) = self.jobs.get_mut(&id) {
            job.retry_at = Some(Instant::now() + self.config.seed_retry);
        }
    }

    pub(super) fn retry_seeds(&mut self, now: Instant) -> bool {
        let mut due = false;
        for job in self.jobs.values_mut() {
            if job.retry_at.is_some_and(|at| at <= now) {
                job.retry_at = None;
                due = true;
            }
        }
        due
    }

    pub(super) fn start_seed(&mut self, id: TorrentId) {
        let Some(job) = self.jobs.get(&id) else { return };
        let Some(metainfo) = job.metainfo.clone() else { return };
        let Ok(wanted) = files::wanted(&metainfo, &job.record.selection) else { return };
        let dir = job.record.dir.clone();
        let (look_metainfo, look_dir, look_wanted) = (metainfo.clone(), dir.clone(), wanted.clone());
        let check = self.reach.ask(&dir, move |disk| check_files(disk, &look_metainfo, &look_dir, &look_wanted));
        match check {
            Ok(FilesCheck::Ready) => {}
            Ok(FilesCheck::Missing) => {
                self.end_seeding(id, SeedingEnd::FilesMissing);
                return;
            }
            Ok(FilesCheck::Wait) | Err(_) => {
                self.wait_to_seed(id);
                return;
            }
        }
        let resume_data = match self.store.resume(id) {
            Ok(data) => data,
            Err(_) => {
                self.wait_to_seed(id);
                return;
            }
        };
        let seed = AddTorrent {
            id,
            source: AddSource::Metainfo(metainfo.bytes.clone()),
            save_path: dir,
            wanted: Some(wanted),
            resume_data,
            paused: false,
            seed_only: true,
        };
        self.add(seed, None);
        if let Some(job) = self.jobs.get_mut(&id) {
            job.retry_at = None;
            job.observed = Observed::InEngine(Phase::Seeding);
            job.seeded = true;
            job.discard_save = false;
        }
        self.publish(id);
        self.apply_seed_hold(Instant::now());
    }

    fn leave_after_check(&mut self, id: TorrentId, was_seeding: bool) {
        if was_seeding {
            self.leave_engine(id);
        } else if let Some(job) = self.jobs.get_mut(&id) {
            job.observed = Observed::InEngine(Phase::Paused);
        }
    }

    pub(super) fn note_reopened(&self, id: TorrentId, lifetime: Option<Lifetime>) {
        record_end(SeedingEnd::Reopened, lifetime);
        log(&format!("{} stopped seeding: reopened", Self::short(id)));
    }

    #[expect(clippy::too_many_arguments, reason = "each argument is one field of the check event")]
    pub(super) fn checked_seeded(
        &mut self,
        id: TorrentId,
        mode: Verify,
        damaged: u32,
        verified: u64,
        piece_map: Option<PieceMap>,
        files: &[u64],
        was_seeding: bool,
    ) {
        let Some(job) = self.jobs.get(&id) else { return };
        let intent = job.record.intent.clone();
        let marked = job.record.seeding.is_some();
        let lifetime = job.stats.lifetime;
        let short = id.to_hex()[..6].to_string();
        let record = |store: &mut Store, intent: Option<&Intent>| {
            persist(&format!("save the check of {short}"), store.record_check(id, intent, verified, piece_map, files));
        };
        if let Intent::Done { finished_at } = &intent {
            match (damaged, mode) {
                (0, _) if was_seeding && self.jobs[&id].record.seeding == Some(SeedingMark::On) => {
                    if let Some(job) = self.jobs.get_mut(&id) {
                        job.observed = Observed::InEngine(Phase::Seeding);
                    }
                    self.apply_seed_hold(Instant::now());
                }
                (0, _) => {
                    let done = Intent::Done { finished_at: *finished_at };
                    persist(&format!("save that {short} is done"), self.store.set_intent(id, &done));
                    if let Some(job) = self.jobs.get_mut(&id) {
                        job.record.intent = done;
                    }
                    self.leave_after_check(id, was_seeding);
                }
                (_, Verify::Repair) => {
                    record(&mut self.store, Some(&Intent::Running));
                    if let Some(job) = self.jobs.get_mut(&id) {
                        job.record.intent = Intent::Running;
                        job.record.seeding = None;
                    }
                    if marked {
                        self.note_reopened(id, lifetime);
                    }
                    self.leave_after_check(id, was_seeding);
                }
                (_, Verify::Report) => {
                    let error = Error::new(
                        ErrorCode::VerificationFailed,
                        format!(
                            "{} in the selected files",
                            torrential_core::units::count(damaged as usize, "damaged piece")
                        ),
                    )
                    .with_hint(format!("run torrential verify {short} --repair to download them again"))
                    .with_next(format!("torrential verify {short} --repair"));
                    let failed = Intent::Failed { error };
                    record(&mut self.store, Some(&failed));
                    if let Some(job) = self.jobs.get_mut(&id) {
                        job.record.intent = failed;
                        job.record.seeding = None;
                    }
                    if marked {
                        self.note_reopened(id, lifetime);
                    }
                    self.leave_after_check(id, was_seeding);
                }
            }
        } else if matches!(intent, Intent::Running) {
            if damaged > 0 {
                record(&mut self.store, None);
            }
            if let Some(job) = self.jobs.get_mut(&id) {
                job.record.seeding = None;
            }
            if marked {
                self.note_reopened(id, lifetime);
            }
            self.leave_after_check(id, was_seeding);
        }
    }
}

fn check_files(disk: &dyn Disk, metainfo: &Metainfo, dir: &Path, wanted: &[bool]) -> FilesCheck {
    if !disk.exists(dir) {
        return FilesCheck::Wait;
    }
    let mut missing = false;
    for (file, wanted) in metainfo.files.iter().zip(wanted) {
        if !*wanted {
            continue;
        }
        let path = files::path(metainfo, file, dir);
        match disk.file_len(&path) {
            Ok(Some(len)) if len == file.size => {}
            Ok(Some(_) | None) => missing = true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => missing = true,
            Err(_) => return FilesCheck::Wait,
        }
    }
    if missing { FilesCheck::Missing } else { FilesCheck::Ready }
}
