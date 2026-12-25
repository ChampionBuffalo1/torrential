use std::path::Path;
use std::time::{Duration, Instant};

use torrential_core::metrics::{self, SeedingEnd};
use torrential_core::{Error, PieceMap, TorrentId};

pub(super) use super::super::book::lifetime_or_zero;
use super::super::book::{Intent, JobEntry, Observed, Phase, SeedingMark, Verify, ratio_base};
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

pub(super) fn limit_reached(limits: &Seeding, lifetime: Lifetime, selected_size: u64) -> Option<SeedingEnd> {
    if limits.time.is_some_and(|time| lifetime.finished_for >= time) {
        return Some(SeedingEnd::Time);
    }
    let base = ratio_base(lifetime, selected_size);
    if limits.ratio.is_some_and(|ratio| lifetime.uploaded as f64 >= ratio * base as f64) {
        return Some(SeedingEnd::Ratio);
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FilesCheck {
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
        job.forget_sources();
        self.streams.forget_seed(id);
        if in_engine {
            self.engine.send(id, move |e| e.remove(id));
            self.drain(id);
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

    pub(super) fn seed_files_check(&self, job: &JobEntry) -> Result<FilesCheck, Error> {
        let Some(metainfo) = job.metainfo.clone() else { return Ok(FilesCheck::Wait) };
        let Ok(wanted) = files::wanted(&metainfo, &job.record.selection) else { return Ok(FilesCheck::Wait) };
        let (dir, look_dir) = (job.record.dir.clone(), job.record.dir.clone());
        self.reach.ask(&dir, move |disk| check_files(disk, &metainfo, &look_dir, &wanted))
    }

    pub(super) fn start_seed(&mut self, id: TorrentId) {
        let Some(job) = self.jobs.get(&id) else { return };
        match self.seed_files_check(job) {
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
        let Some(job) = self.jobs.get(&id) else { return };
        let Some(metainfo) = job.metainfo.clone() else { return };
        let Ok(wanted) = files::wanted(&metainfo, &job.record.selection) else { return };
        let dir = job.record.dir.clone();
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
        }
        self.publish(id);
        self.apply_seed_hold(Instant::now());
    }

    fn leave_after_check(&mut self, id: TorrentId, was_seeding: bool) {
        if self.jobs.get(&id).is_none_or(|job| job.observed != Observed::InEngine(Phase::Checking)) {
            return;
        }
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

    pub(super) fn note_failed(&self, id: TorrentId, lifetime: Option<Lifetime>) {
        record_end(SeedingEnd::Failed, lifetime);
        log(&format!("{} stopped seeding: failed", Self::short(id)));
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
                    if let Some(job) = self.jobs.get_mut(&id)
                        && job.observed == Observed::InEngine(Phase::Checking)
                    {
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
                    let failed = Intent::Failed { error: super::verification_failed(&short, damaged) };
                    record(&mut self.store, Some(&failed));
                    if let Some(job) = self.jobs.get_mut(&id) {
                        job.record.intent = failed;
                        job.record.seeding = None;
                    }
                    if marked {
                        self.note_failed(id, lifetime);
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
    if !disk.is_dir(dir) {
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

#[cfg(test)]
mod tests {
    use super::super::super::metainfo::MetaFile;
    use super::*;
    use crate::disk::{FakeDisk, Space};
    use torrential_core::InfoHash;

    fn metainfo() -> Metainfo {
        Metainfo::new(
            InfoHash::V1([7; 20]),
            "set".into(),
            vec![MetaFile { path: "a.mkv".into(), size: 100 }],
            false,
            Vec::new(),
        )
        .unwrap()
    }

    fn fake_disk() -> FakeDisk {
        FakeDisk::new(Space { device: 0, total: 1 << 40, free: 1 << 39 })
    }

    #[test]
    fn seed_files_need_a_folder_and_matching_file_lengths() {
        let disk = fake_disk();
        let metainfo = metainfo();
        let wanted = [true];
        let dir = Path::new("/d");
        assert!(matches!(check_files(&disk, &metainfo, dir, &wanted), FilesCheck::Wait));
        disk.directory(dir);
        assert!(matches!(check_files(&disk, &metainfo, dir, &wanted), FilesCheck::Missing));
        let path = files::path(&metainfo, &metainfo.files[0], dir);
        disk.file_with_allocated(&path, 100, 40);
        assert!(matches!(check_files(&disk, &metainfo, dir, &wanted), FilesCheck::Ready));
        disk.file_with_allocated(&path, 99, 40);
        assert!(matches!(check_files(&disk, &metainfo, dir, &wanted), FilesCheck::Missing));

        let linked = fake_disk();
        linked.link(dir);
        linked.file_with_allocated(&path, 100, 40);
        assert!(matches!(check_files(&linked, &metainfo, dir, &wanted), FilesCheck::Wait));
    }
}
