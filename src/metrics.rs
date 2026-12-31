//! Local, one-second Windows samples. Only the top three process names leave this thread.
use crate::gpu::{Gpu, GpuSampler};
use std::{
    collections::HashMap,
    ptr::{null, null_mut},
    sync::mpsc::{Receiver, TrySendError, sync_channel},
    thread,
    time::{Duration, Instant},
};
use sysinfo::{MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use windows_sys::{
    Win32::{
        Foundation::FILETIME,
        NetworkManagement::{
            IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2},
            Ndis::IfOperStatusUp,
        },
        System::{Performance::*, Threading::GetSystemTimes},
    },
    core::w,
};

#[derive(Clone, Debug, Default)]
pub struct Sample {
    pub gpus: Vec<Gpu>,
    pub cpu: f32,
    pub memory: f32,
    /// Physical RAM in use, in bytes.
    pub used: u64,
    /// Physical RAM visible to Windows, in bytes.
    pub total: u64,
    // Bytes per second. The corresponding flag must be true for a rate to be valid.
    pub read: f64,
    pub write: f64,
    pub download: f64,
    pub upload: f64,
    pub disk_ok: bool,
    pub network_ok: bool,
    pub top_cpu: Vec<(String, f32)>,
    pub top_memory: Vec<(String, u64)>,
}

impl Sample {
    /// Available physical bytes from this sample. On Windows sysinfo computes
    /// used memory as ullTotalPhys - ullAvailPhys from GlobalMemoryStatusEx.
    pub fn available(&self) -> Option<u64> {
        if self.total == 0 {
            return None;
        }
        self.total.checked_sub(self.used)
    }
}

pub fn start() -> Receiver<Sample> {
    let (tx, rx) = sync_channel(1);
    thread::spawn(move || {
        let mut system = System::new();
        let mut gpu = GpuSampler::new();
        let mut disk = Disk::open();
        let mut retry_disk = Instant::now();
        let mut previous = None;
        loop {
            let started = Instant::now();
            system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
            system.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing().with_cpu().with_memory(),
            );
            let Some(now) = Snapshot::capture(&system) else {
                return;
            };
            let rates = disk.as_ref().and_then(Disk::sample);
            // Prime GPU rate counters alongside the CPU and disk baselines.
            let gpus = gpu.sample();
            if rates.is_none() && retry_disk.elapsed() >= Duration::from_secs(30) {
                disk = Disk::open();
                retry_disk = Instant::now();
            }
            // The first reading primes all counters. Never display lifetime totals as rates.
            if let Some(last) = previous.as_ref() {
                let Some(mut sample) = now.sample(last, &system, rates) else {
                    previous = Some(now);
                    thread::sleep(Duration::from_secs(1));
                    continue;
                };
                sample.gpus = gpus;
                // A dialog may suspend painting. Keep sampling without building a backlog.
                if let Err(TrySendError::Disconnected(_)) = tx.try_send(sample) {
                    return;
                }
            }
            previous = Some(now);
            thread::sleep(Duration::from_secs(1).saturating_sub(started.elapsed()));
        }
    });
    rx
}

struct Snapshot {
    time: Instant,
    idle: u64,
    total: u64,
    process_ms: HashMap<Pid, u64>,
    links: HashMap<u64, (u64, u64)>,
}

impl Snapshot {
    fn capture(system: &System) -> Option<Self> {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: each output points to a distinct initialized FILETIME.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        Some(Self {
            time: Instant::now(),
            idle: ticks(idle),
            // Kernel time includes idle time. Ticks cover the calling processor group.
            total: ticks(kernel) + ticks(user),
            process_ms: system
                .processes()
                .iter()
                .map(|(&pid, p)| (pid, p.accumulated_cpu_time()))
                .collect(),
            links: network_counters(),
        })
    }

    fn sample(&self, last: &Self, system: &System, disk: Option<(f64, f64)>) -> Option<Sample> {
        let ticks = self.total.checked_sub(last.total)?;
        let idle = self.idle.checked_sub(last.idle)?;
        let total = system.total_memory();
        if ticks == 0 || total == 0 {
            return None;
        }
        let used = system.used_memory();
        let elapsed = self.time.duration_since(last.time).as_secs_f64();
        let network = network_rates(&last.links, &self.links, elapsed);
        let (download, upload) = network.unwrap_or_default();
        let (read, write) = disk.unwrap_or_default();

        let mut cpu = Vec::new();
        let mut memory = Vec::new();
        for (&pid, p) in system.processes() {
            if pid.as_u32() == 0 {
                continue;
            }
            if let Some(&before) = last.process_ms.get(&pid)
                && let Some(ms) = p.accumulated_cpu_time().checked_sub(before)
                && ms > 0
            {
                cpu.push((p.name(), ms));
            }
            if p.memory() > 0 {
                memory.push((p.name(), p.memory()));
            }
        }
        cpu.sort_unstable_by_key(|p| std::cmp::Reverse(p.1));
        memory.sort_unstable_by_key(|p| std::cmp::Reverse(p.1));
        Some(Sample {
            gpus: Vec::new(),
            cpu: (100.0 * ticks.saturating_sub(idle) as f64 / ticks as f64) as f32,
            memory: (100.0 * used as f64 / total as f64) as f32,
            used,
            total,
            read,
            write,
            download,
            upload,
            disk_ok: disk.is_some(),
            network_ok: network.is_some(),
            top_cpu: cpu
                .into_iter()
                .take(3)
                .map(|(name, ms)| {
                    (
                        name.to_string_lossy().into_owned(),
                        process_percent(ms, ticks),
                    )
                })
                .collect(),
            top_memory: memory
                .into_iter()
                .take(3)
                .map(|(name, bytes)| (name.to_string_lossy().into_owned(), bytes))
                .collect(),
        })
    }
}

fn process_percent(ms: u64, ticks: u64) -> f32 {
    // A FILETIME tick is 100 ns, so 1 ms is 10,000 ticks.
    (ms as f64 * 10_000.0 * 100.0 / ticks as f64).min(100.0) as f32
}

fn network_counters() -> HashMap<u64, (u64, u64)> {
    let mut table: *mut MIB_IF_TABLE2 = null_mut();
    let mut links = HashMap::new();
    // SAFETY: GetIfTable2 allocates a variable-length table of NumEntries rows.
    // Copy scalar fields only, then release the entire allocation with FreeMibTable.
    unsafe {
        if GetIfTable2(&mut table) == 0 && !table.is_null() {
            let first = (&raw const (*table).Table).cast::<MIB_IF_ROW2>();
            let rows = std::slice::from_raw_parts(first, (*table).NumEntries as usize);
            for row in rows {
                // The two low bits are HardwareInterface and FilterInterface respectively.
                if row.OperStatus == IfOperStatusUp
                    && row.InterfaceAndOperStatusFlags._bitfield & 3 == 1
                {
                    links.insert(row.InterfaceLuid.Value, (row.InOctets, row.OutOctets));
                }
            }
            FreeMibTable(table.cast());
        }
    }
    links
}

fn network_rates(
    previous: &HashMap<u64, (u64, u64)>,
    current: &HashMap<u64, (u64, u64)>,
    seconds: f64,
) -> Option<(f64, f64)> {
    if seconds <= 0.0 {
        return None;
    }
    // Compute deltas per adapter. Reconnected or reset links need a new baseline.
    current
        .iter()
        .filter_map(|(id, &(down, up))| {
            let &(last_down, last_up) = previous.get(id)?;
            Some((
                down.checked_sub(last_down)? as f64,
                up.checked_sub(last_up)? as f64,
            ))
        })
        .reduce(|(a, b), (c, d)| (a + c, b + d))
        .map(|(down, up)| (down / seconds, up / seconds))
}

struct Disk {
    query: PDH_HQUERY,
    read: PDH_HCOUNTER,
    write: PDH_HCOUNTER,
}

impl Disk {
    fn open() -> Option<Self> {
        let mut disk = Self {
            query: null_mut(),
            read: null_mut(),
            write: null_mut(),
        };
        // SAFETY: PDH owns the handles. Each pointer is an output slot or a constant
        // null-terminated UTF-16 string. English counter names also work on Chinese Windows.
        unsafe {
            if PdhOpenQueryW(null(), 0, &mut disk.query) != 0
                || PdhAddEnglishCounterW(
                    disk.query,
                    w!(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"),
                    0,
                    &mut disk.read,
                ) != 0
                || PdhAddEnglishCounterW(
                    disk.query,
                    w!(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec"),
                    0,
                    &mut disk.write,
                ) != 0
            {
                return None;
            }
        }
        Some(disk)
    }

    fn sample(&self) -> Option<(f64, f64)> {
        // SAFETY: all three handles live until Disk is dropped by the sampling thread.
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let read = |counter| {
                let mut result = PDH_FMT_COUNTERVALUE::default();
                if PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, null_mut(), &mut result)
                    != 0
                    || !matches!(
                        result.CStatus,
                        PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
                    )
                {
                    return None;
                }
                let value = result.Anonymous.doubleValue;
                (value.is_finite() && value >= 0.0).then_some(value)
            };
            Some((read(self.read)?, read(self.write)?))
        }
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        if !self.query.is_null() {
            // SAFETY: this is the sole owner. Closing the query releases its counters.
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn available_ram_distinguishes_full_memory_from_invalid_samples() {
        let mut s = Sample::default();
        assert_eq!(s.available(), None);
        s.total = 64 << 30;
        s.used = 17 << 30;
        assert_eq!(s.available(), Some(47 << 30));
        s.used = s.total;
        assert_eq!(s.available(), Some(0));
        s.used += 1;
        assert_eq!(s.available(), None);
    }

    #[test]
    fn one_busy_core_on_eight_cores_is_twelve_and_a_half_percent() {
        assert_eq!(process_percent(1_000, 80_000_000), 12.5);
        assert_eq!(process_percent(8_001, 80_000_000), 100.0);
    }

    #[test]
    fn network_rates_ignore_resets_and_added_or_removed_links() {
        let before = HashMap::from([
            (1, (100, 90)),
            (2, (900, 700)),
            (3, (500, 500)),
            (5, (0, 0)),
        ]);
        let after = HashMap::from([
            (1, (300, 130)),
            (2, (4, 8)),
            (4, (9000, 9000)),
            (5, (40, 30)),
        ]);
        assert_eq!(network_rates(&before, &after, 2.0), Some((120.0, 35.0)));
        assert_eq!(network_rates(&before, &HashMap::new(), 1.0), None);
        assert_eq!(network_rates(&HashMap::new(), &after, 1.0), None);
        assert_eq!(network_rates(&before, &after, 0.0), None);
    }

    #[test]
    fn samples_have_bounded_percentages_and_rates() {
        let sample = start().recv_timeout(Duration::from_secs(12)).unwrap();
        assert!((0.0..=100.0).contains(&sample.cpu));
        assert!((0.0..=100.0).contains(&sample.memory));
        assert!(sample.total > 0 && sample.used <= sample.total);
        assert_eq!(sample.available().unwrap() + sample.used, sample.total);
        for gpu in &sample.gpus {
            assert!(gpu.usage.is_some() || gpu.used.is_some() || gpu.capacity.is_some());
            assert!(gpu.usage.is_none_or(|v| (0.0..=100.0).contains(&v)));
            assert_ne!(gpu.capacity, Some(0));
        }
        assert!(sample.top_cpu.len() <= 3 && sample.top_memory.len() <= 3);
        assert!(
            sample
                .top_cpu
                .iter()
                .all(|(_, v)| (0.0..=100.0).contains(v))
        );
        for (ok, a, b) in [
            (sample.disk_ok, sample.read, sample.write),
            (sample.network_ok, sample.download, sample.upload),
        ] {
            assert!(a.is_finite() && b.is_finite() && a >= 0.0 && b >= 0.0);
            assert!(ok || (a == 0.0 && b == 0.0));
        }
    }
}
