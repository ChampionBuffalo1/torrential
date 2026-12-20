//! Samples engine, ffmpeg child, host and cgroup CPU and memory health into Prometheus gauges
//! and counters on a background task, so a scrape never waits on platform files.

use std::time::Duration;

use torrential_core::metrics::{self, ResourceScope};

#[cfg(any(target_os = "linux", test))]
use std::collections::HashMap;

const EVERY: Duration = Duration::from_secs(5);

/// Samples every five seconds. Short ffprobe and thumbnail children often finish between samples
/// and are missed by the child CPU counter.
pub(crate) async fn run() {
    let mut every = tokio::time::interval(EVERY);
    let mut children = ChildState::default();
    loop {
        every.tick().await;
        sample(&mut children);
    }
}

fn sample(children: &mut ChildState) {
    metrics::resource_sampler_up(ResourceScope::Process, collect_process());
    metrics::resource_sampler_up(ResourceScope::Children, collect_children(children));
    metrics::resource_sampler_up(ResourceScope::Host, collect_host());
    metrics::resource_sampler_up(ResourceScope::Cgroup, collect_cgroup());
}

#[cfg(target_os = "linux")]
type ChildState = ChildCpu;

#[cfg(not(target_os = "linux"))]
#[derive(Default)]
struct ChildState;

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq)]
struct Stat {
    comm: String,
    ppid: u32,
    utime: u64,
    stime: u64,
    num_threads: u64,
}

/// Fields after the command name in a `/proc/<pid>/stat` line: state, parent, CPU ticks, threads.
#[cfg(any(target_os = "linux", test))]
fn parse_stat(line: &str) -> Option<Stat> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    if close <= open {
        return None;
    }
    let comm = line[open + 1..close].to_string();
    let rest: Vec<&str> = line[close + 1..].split_whitespace().collect();
    if rest.len() < 18 {
        return None;
    }
    Some(Stat {
        comm,
        ppid: rest[1].parse().ok()?,
        utime: rest[11].parse().ok()?,
        stime: rest[12].parse().ok()?,
        num_threads: rest[17].parse().ok()?,
    })
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq)]
struct Statm {
    virtual_pages: u64,
    resident_pages: u64,
}

#[cfg(any(target_os = "linux", test))]
fn parse_statm(text: &str) -> Option<Statm> {
    let mut fields = text.split_whitespace();
    Some(Statm { virtual_pages: fields.next()?.parse().ok()?, resident_pages: fields.next()?.parse().ok()? })
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Default)]
struct ChildCpu {
    seen: HashMap<u32, f64>,
    total: f64,
}

#[cfg(any(target_os = "linux", test))]
impl ChildCpu {
    /// Counts a new PID from zero and sums only positive CPU deltas, keeping the total when a
    /// child exits.
    fn sample(&mut self, current: impl IntoIterator<Item = (u32, f64)>) -> f64 {
        let current: HashMap<u32, f64> = current.into_iter().collect();
        for (&pid, &cpu) in &current {
            let previous = self.seen.get(&pid).copied().unwrap_or(0.0);
            let delta = cpu - previous;
            if delta > 0.0 {
                self.total += delta;
            }
        }
        self.seen = current;
        self.total
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq)]
struct ProcStat {
    busy_ticks: u64,
    cores: u32,
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_stat(text: &str) -> Option<ProcStat> {
    let mut busy_ticks = None;
    let mut cores = 0u32;
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else { continue };
        if name == "cpu" {
            let values: Vec<u64> = fields.map_while(|value| value.parse::<u64>().ok()).collect();
            if values.len() < 4 {
                return None;
            }
            let at = |index: usize| values.get(index).copied().unwrap_or(0);
            busy_ticks = Some(at(0) + at(1) + at(2) + at(5) + at(6) + at(7));
        } else if name
            .strip_prefix("cpu")
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
        {
            cores = cores.saturating_add(1);
        }
    }
    Some(ProcStat { busy_ticks: busy_ticks?, cores })
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq)]
struct MemInfo {
    total_bytes: u64,
    available_bytes: u64,
}

#[cfg(any(target_os = "linux", test))]
fn parse_meminfo(text: &str) -> Option<MemInfo> {
    let value = |key: &str| -> Option<u64> {
        let line = text.lines().find(|line| line.starts_with(key))?;
        let mut fields = line.split_whitespace();
        fields.next()?;
        let amount: u64 = fields.next()?.parse().ok()?;
        let scale = match fields.next() {
            Some(unit) if unit.eq_ignore_ascii_case("kb") => 1024,
            _ => 1,
        };
        amount.checked_mul(scale)
    };
    Some(MemInfo { total_bytes: value("MemTotal:")?, available_bytes: value("MemAvailable:")? })
}

#[cfg(any(target_os = "linux", test))]
fn parse_cgroup_memory(current: &str, stats: &str) -> Option<u64> {
    let current: u64 = current.trim().parse().ok()?;
    let inactive = stats.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        if fields.next()? != "inactive_file" {
            return None;
        }
        fields.next()?.parse::<u64>().ok()
    })?;
    Some(current.saturating_sub(inactive))
}

#[cfg(any(target_os = "linux", test))]
fn parse_cgroup_memory_limit(max: &str) -> Option<u64> {
    let max = max.trim();
    if max == "max" { None } else { max.parse().ok() }
}

#[cfg(any(target_os = "linux", test))]
fn parse_cgroup_cpu_stat(stats: &str) -> Option<f64> {
    let usec = stats.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        if fields.next()? != "usage_usec" {
            return None;
        }
        fields.next()?.parse::<u64>().ok()
    })?;
    Some(usec as f64 / 1_000_000.0)
}

#[cfg(any(target_os = "linux", test))]
fn parse_cgroup_cpu_max(max: &str) -> Option<f64> {
    let mut fields = max.split_whitespace();
    let quota = fields.next()?;
    if quota == "max" {
        return None;
    }
    let quota: u64 = quota.parse().ok()?;
    let period: u64 = fields.next()?.parse().ok()?;
    if period == 0 { None } else { Some(quota as f64 / period as f64) }
}

#[cfg(target_os = "linux")]
fn ticks_per_second() -> f64 {
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks > 0 { ticks as f64 } else { 100.0 }
}

#[cfg(target_os = "linux")]
fn page_size() -> u64 {
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if size > 0 { size as u64 } else { 4096 }
}

#[cfg(target_os = "linux")]
fn collect_process() -> bool {
    let (Ok(stat), Ok(statm)) =
        (std::fs::read_to_string("/proc/self/stat"), std::fs::read_to_string("/proc/self/statm"))
    else {
        return false;
    };
    let (Some(stat), Some(statm)) = (parse_stat(&stat), parse_statm(&statm)) else { return false };
    let ticks = ticks_per_second();
    metrics::process_cpu_seconds((stat.utime + stat.stime) as f64 / ticks);
    let page = page_size();
    metrics::process_resident_memory(statm.resident_pages.saturating_mul(page));
    metrics::process_virtual_memory(statm.virtual_pages.saturating_mul(page));
    metrics::process_threads(stat.num_threads);
    if let Ok(entries) = std::fs::read_dir("/proc/self/fd") {
        metrics::process_open_fds(entries.flatten().count() as u64);
    }
    true
}

#[cfg(all(unix, not(target_os = "linux")))]
fn collect_process() -> bool {
    let mut usage = unsafe { std::mem::zeroed::<libc::rusage>() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
        return false;
    }
    let seconds = |time: libc::timeval| time.tv_sec as f64 + time.tv_usec as f64 / 1_000_000.0;
    metrics::process_cpu_seconds(seconds(usage.ru_utime) + seconds(usage.ru_stime));
    true
}

#[cfg(not(unix))]
fn collect_process() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn collect_children(state: &mut ChildCpu) -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else { return false };
    let own = std::process::id();
    let ticks = ticks_per_second();
    let page = page_size();
    let mut children = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else { continue };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { continue };
        let Some(stat) = parse_stat(&stat) else { continue };
        if stat.ppid != own || (stat.comm != "ffmpeg" && stat.comm != "ffprobe") {
            continue;
        }
        let cpu = (stat.utime + stat.stime) as f64 / ticks;
        let resident = std::fs::read_to_string(format!("/proc/{pid}/statm"))
            .ok()
            .and_then(|text| parse_statm(&text))
            .map_or(0, |statm| statm.resident_pages.saturating_mul(page));
        children.push((pid, cpu, resident));
    }
    let total_cpu = state.sample(children.iter().map(|&(pid, cpu, _)| (pid, cpu)));
    let resident_memory: u64 = children.iter().map(|&(_, _, resident)| resident).sum();
    metrics::ffmpeg_cpu_seconds(total_cpu);
    metrics::ffmpeg_resident_memory(resident_memory);
    metrics::ffmpeg_processes(children.len());
    true
}

#[cfg(not(target_os = "linux"))]
fn collect_children(_: &mut ChildState) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn collect_host() -> bool {
    let stat = std::fs::read_to_string("/proc/stat").ok().and_then(|text| parse_proc_stat(&text));
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok().and_then(|text| parse_meminfo(&text));
    let ticks = ticks_per_second();
    if let Some(stat) = &stat {
        metrics::host_cpu_seconds(stat.busy_ticks as f64 / ticks);
        if stat.cores > 0 {
            metrics::host_cpu_cores(f64::from(stat.cores));
        }
    }
    if let Some(meminfo) = &meminfo {
        metrics::host_memory(meminfo.total_bytes, meminfo.available_bytes);
    }
    stat.is_some() || meminfo.is_some()
}

#[cfg(not(target_os = "linux"))]
fn collect_host() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn collect_cgroup() -> bool {
    let root = std::path::Path::new("/sys/fs/cgroup");
    let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();
    let mut any = false;
    if let (Some(current), Some(stats)) = (read("memory.current"), read("memory.stat"))
        && let Some(bytes) = parse_cgroup_memory(&current, &stats)
    {
        metrics::cgroup_memory_working_set(bytes);
        any = true;
    }
    if let Some(limit) = read("memory.max")
        && let Some(bytes) = parse_cgroup_memory_limit(&limit)
    {
        metrics::cgroup_memory_limit(bytes);
        any = true;
    }
    if let Some(stats) = read("cpu.stat")
        && let Some(secs) = parse_cgroup_cpu_stat(&stats)
    {
        metrics::cgroup_cpu_seconds(secs);
        any = true;
    }
    if let Some(max) = read("cpu.max")
        && let Some(cores) = parse_cgroup_cpu_max(&max)
    {
        metrics::cgroup_cpu_cores(cores);
        any = true;
    }
    any
}

#[cfg(not(target_os = "linux"))]
fn collect_cgroup() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stat_line_keeps_its_command_ticks_and_threads() {
        let line = "4242 (ffmpeg (copy)) S 1 4242 4242 0 -1 4194560 1200 0 0 0 15 7 0 0 20 0 4 0 12345 678900 123 \
                    18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0";
        let stat = parse_stat(line).unwrap();
        assert_eq!(stat, Stat { comm: "ffmpeg (copy)".into(), ppid: 1, utime: 15, stime: 7, num_threads: 4 });
        assert_eq!(parse_statm("2048 512 300 0 0 0 0").unwrap(), Statm { virtual_pages: 2048, resident_pages: 512 });
    }

    #[test]
    fn host_cpu_busy_time_and_memory_come_from_proc_fixtures() {
        let stat = "cpu  100 0 50 800 10 5 0 2 0 0\ncpu0 50 0 25 400 5 2 0 1 0 0\ncpu1 50 0 25 400 5 3 0 1 0 0\n";
        assert_eq!(parse_proc_stat(stat).unwrap(), ProcStat { busy_ticks: 157, cores: 2 });
        let meminfo = "MemTotal:       16316812 kB\nMemFree:        123456 kB\nMemAvailable:   10000000 kB\n";
        assert_eq!(
            parse_meminfo(meminfo).unwrap(),
            MemInfo { total_bytes: 16316812 * 1024, available_bytes: 10000000 * 1024 }
        );
    }

    #[test]
    fn cgroup_memory_working_set_and_cpu_fixtures_handle_max() {
        let stats = "anon 100\nfile 900\ninactive_file 300\nactive_file 100\n";
        assert_eq!(parse_cgroup_memory("1048576\n", stats).unwrap(), 1048576 - 300);
        assert_eq!(parse_cgroup_memory_limit("max\n"), None);
        assert_eq!(parse_cgroup_memory_limit("536870912\n"), Some(536870912));
        let cpu = "usage_usec 1234000\nuser_usec 1000000\n";
        assert_eq!(parse_cgroup_cpu_stat(cpu).unwrap(), 1.234);
        assert_eq!(parse_cgroup_cpu_max("200000 100000\n"), Some(2.0));
        assert_eq!(parse_cgroup_cpu_max("max 100000\n"), None);
    }

    #[test]
    fn child_cpu_deltas_stay_monotonic_after_a_child_exits() {
        let mut cpu = ChildCpu::default();
        assert_eq!(cpu.sample([(10, 5.0)]), 5.0);
        assert_eq!(cpu.sample([(10, 8.0)]), 8.0);
        assert_eq!(cpu.sample([(10, 9.0), (20, 100.0)]), 109.0);
        assert_eq!(cpu.sample([(20, 101.0)]), 110.0);
        assert_eq!(cpu.sample([(20, 100.5)]), 110.0);
    }
}
