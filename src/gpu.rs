//! One system-wide reading per hardware adapter. DXGI and PDH share adapter
//! LUIDs, even on hybrid laptops with more than one GPU of the same name.
use std::{
    collections::HashMap,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};
use windows_sys::{Win32::System::Performance::*, core::w};

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    pub id: u64,
    pub name: String,
    /// Busiest engine across all processes, in percent.
    pub usage: Option<f32>,
    /// Dedicated bytes only. Shared system memory is never counted as VRAM.
    pub used: Option<u64>,
    /// DXGI dedicated video memory, in bytes, even if PDH is unavailable.
    pub capacity: Option<u64>,
}

fn describe(desc: &DXGI_ADAPTER_DESC1) -> Option<Gpu> {
    if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
        return None;
    }
    let luid = desc.AdapterLuid;
    let name = String::from_utf16_lossy(desc.Description.split(|&u| u == 0).next()?);
    let capacity = desc.DedicatedVideoMemory as u64;
    Some(Gpu {
        id: ((luid.HighPart as u64) << 32) | u64::from(luid.LowPart),
        name: name.trim().to_owned(),
        capacity: (capacity != 0).then_some(capacity),
        ..Default::default()
    })
}

fn enumerate(factory: &IDXGIFactory1) -> Vec<Gpu> {
    // SAFETY: DXGI returns owned COM interfaces; each drops after use. Ignore
    // descriptors that disappear while docking or restarting a display driver.
    (0..)
        .map_while(|i| unsafe { factory.EnumAdapters1(i).ok() })
        .filter_map(|a| unsafe { a.GetDesc1().ok() })
        .filter_map(|d| describe(&d))
        .collect()
}

pub(crate) fn adapters() -> Vec<Gpu> {
    // The temperature worker only needs a snapshot, without PDH queries.
    unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }
        .map(|factory| enumerate(&factory))
        .unwrap_or_default()
}

pub struct GpuSampler {
    factory: Option<IDXGIFactory1>,
    devices: Vec<Gpu>,
    query: Option<Counters>,
    retry: Instant,
}

impl GpuSampler {
    pub fn new() -> Self {
        let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok();
        let devices = factory.as_ref().map(enumerate).unwrap_or_default();
        Self {
            factory,
            query: if devices.is_empty() {
                None
            } else {
                Counters::open()
            },
            devices,
            retry: Instant::now(),
        }
    }

    pub fn sample(&mut self) -> Vec<Gpu> {
        // The list attached to an existing factory does not follow hot-plug.
        if self
            .factory
            .as_ref()
            .is_some_and(|f| !unsafe { f.IsCurrent() }.as_bool())
        {
            *self = Self::new();
        }
        let mut cards = self.devices.clone();
        let complete = self.query.as_ref().is_some_and(|q| q.collect(&mut cards));
        if !complete && self.retry.elapsed() >= Duration::from_secs(30) {
            *self = Self::new();
            if let Some(query) = &self.query {
                // A replacement query needs a baseline for the *next* sample.
                // In particular a missing memory counter must not make an
                // otherwise valid utilization graph drop a point every retry.
                unsafe { PdhCollectQueryData(query.query) };
            }
        }
        visible_cards(cards)
    }
}

fn visible_cards(cards: Vec<Gpu>) -> Vec<Gpu> {
    // Keep each measured LUID, even for identical cards. A display mirror may
    // also repeat the same DXGI description without exposing any counters.
    // Show capacity alone once when no matching card has live measurements.
    let measured = |g: &Gpu| g.used.is_some() || g.usage.is_some();
    let mut rows = Vec::with_capacity(cards.len());
    for card in cards {
        let same = |g: &Gpu| g.name == card.name && g.capacity == card.capacity;
        if measured(&card) {
            rows.retain(|g| measured(g) || !same(g));
        } else if card.capacity.is_none() || rows.iter().any(same) {
            continue;
        }
        rows.push(card);
    }
    rows
}

// PDH instances: [pid_N_]luid_0xHHHHHHHH_0xLLLLLLLL_phys_N[_eng_N_engtype_...]
fn instance(name: &str) -> Option<(u64, u32, Option<u32>)> {
    let (_, rest) = name.split_once("luid_")?;
    let mut fields = rest.split('_');
    let mut part = || u32::from_str_radix(fields.next()?.strip_prefix("0x")?, 16).ok();
    let id = (u64::from(part()?) << 32) | u64::from(part()?);
    if fields.next()? != "phys" {
        return None;
    }
    let phys = fields.next()?.parse().ok()?;
    let engine = match fields.next() {
        Some("eng") => Some(fields.next()?.parse().ok()?),
        None => None,
        _ => return None,
    };
    Some((id, phys, engine))
}

#[derive(Default)]
struct Engines(HashMap<(u64, u32, u32), f64>);

impl Engines {
    fn add(&mut self, name: &str, percent: f64) {
        if let Some((id, phys, Some(engine))) = instance(name) {
            *self.0.entry((id, phys, engine)).or_default() += percent;
        }
    }

    fn apply(self, cards: &mut [Gpu]) {
        // Add time slices on the same engine, then take the maximum across
        // independent engines. A concurrent copy does not add to a 3D load.
        for ((id, _, _), total) in self.0 {
            if let Some(g) = cards.iter_mut().find(|g| g.id == id) {
                g.usage = Some(g.usage.unwrap_or(0.).max(total.min(100.) as f32));
            }
        }
    }
}

struct Counters {
    query: PDH_HQUERY,
    engine: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
}

fn dedicated(cards: &mut [Gpu], name: &str, value: f64) {
    // A linked adapter has a single DXGI descriptor. Keep the primary
    // physical node's VRAM reading with its capacity.
    if let Some((id, 0, None)) = instance(name)
        && let Some(g) = cards.iter_mut().find(|g| g.id == id)
    {
        g.used = Some(value as u64);
    }
}

impl Counters {
    fn open() -> Option<Self> {
        let mut q = Self {
            query: null_mut(),
            engine: null_mut(),
            memory: null_mut(),
        };
        // SAFETY: these are static NUL-terminated paths and valid output slots.
        // PDH translates English counter names on non-English Windows installs.
        unsafe {
            if PdhOpenQueryW(null(), 0, &mut q.query) != 0 {
                return None;
            }
            let add = |path| {
                let mut h = null_mut();
                if PdhAddEnglishCounterW(q.query, path, 0, &mut h) == 0 {
                    h
                } else {
                    null_mut()
                }
            };
            q.engine = add(w!(r"\GPU Engine(*)\Utilization Percentage"));
            q.memory = add(w!(r"\GPU Adapter Memory(*)\Dedicated Usage"));
        }
        (!q.engine.is_null() || !q.memory.is_null()).then_some(q)
    }

    fn collect(&self, cards: &mut [Gpu]) -> bool {
        // SAFETY: the sampling thread owns the query throughout this call.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return false;
        }
        let mut engines = Engines::default();
        let ok = Self::read(self.engine, |name, value| engines.add(name, value));
        engines.apply(cards);
        let memory = Self::read(self.memory, |name, value| dedicated(cards, name, value));
        ok && memory
    }

    fn read(h: PDH_HCOUNTER, mut visit: impl FnMut(&str, f64)) -> bool {
        if h.is_null() {
            return false;
        }
        let (mut bytes, mut count) = (0, 0);
        // SAFETY: an aligned array holds both the prefix of counter items and
        // their UTF-16 names. Consume all strings while that buffer is alive.
        unsafe {
            if PdhGetFormattedCounterArrayW(h, PDH_FMT_DOUBLE, &mut bytes, &mut count, null_mut())
                != PDH_MORE_DATA
                || bytes == 0
            {
                return false;
            }
            let n = (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
            let mut data = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); n];
            if PdhGetFormattedCounterArrayW(
                h,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                data.as_mut_ptr(),
            ) != 0
                || count as usize > data.len()
            {
                return false;
            }
            let mut name = String::with_capacity(96);
            let mut valid = false;
            for item in &data[..count as usize] {
                if item.szName.is_null()
                    || !matches!(
                        item.FmtValue.CStatus,
                        PDH_CSTATUS_NEW_DATA | PDH_CSTATUS_VALID_DATA
                    )
                {
                    continue;
                }
                let value = item.FmtValue.Anonymous.doubleValue;
                if value.is_finite() && value >= 0. {
                    let ptr = windows::core::PCWSTR(item.szName);
                    let wide = ptr.as_wide();
                    name.clear();
                    name.extend(
                        char::decode_utf16(wide.iter().copied())
                            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
                    );
                    visit(&name, value);
                    valid = true;
                }
            }
            valid
        }
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        if !self.query.is_null() {
            // SAFETY: a query frees its counters when closed.
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_software_and_shared_ram() {
        let mut desc = DXGI_ADAPTER_DESC1 {
            Flags: DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
            SharedSystemMemory: 8 << 30,
            DedicatedSystemMemory: 256 << 20,
            ..Default::default()
        };
        assert!(describe(&desc).is_none());
        desc.Flags = 0;
        assert_eq!(describe(&desc).unwrap().capacity, None);
        desc.DedicatedVideoMemory = 4 << 30;
        desc.AdapterLuid.HighPart = -1;
        desc.AdapterLuid.LowPart = 0x00aa_1234;
        let gpu = describe(&desc).unwrap();
        assert_eq!(gpu.capacity, Some(4 << 30));
        assert_eq!(gpu.id, 0xffff_ffff_00aa_1234);
    }

    fn cards() -> [Gpu; 3] {
        [0x1f, 0x1_0000_001f, 0x2f].map(|id| Gpu {
            id,
            name: "Same name".into(),
            ..Default::default()
        })
    }

    #[test]
    fn capacity_survives_missing_counters_without_duplicating_mirrors() {
        let mut cards = cards();
        cards[0].capacity = Some(8 << 30);
        cards[1].capacity = Some(8 << 30);
        let rows = visible_cards(cards.clone().into());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].capacity, Some(8 << 30));
        assert_eq!(rows[0].used, None);
        cards[1].used = Some(0);
        cards[2].capacity = Some(4 << 30);
        let rows = visible_cards(cards.clone().into());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, cards[1].id);
        assert_eq!(rows[0].used, Some(0));
        assert_eq!(rows[1].capacity, Some(4 << 30));
        cards[0].usage = Some(25.);
        assert_eq!(visible_cards(cards.into()).len(), 3);
    }

    #[test]
    fn sums_processes_then_picks_busiest_engine_per_luid() {
        let mut cards = cards();
        let mut totals = Engines::default();
        totals.add(
            "pid_9_luid_0x00000000_0x0000001F_phys_0_eng_0_engtype_3D",
            15.,
        );
        totals.add(
            "pid_1_luid_0x00000000_0x0000001F_phys_0_eng_0_engtype_3D",
            35.,
        );
        totals.add(
            "pid_1_luid_0x00000000_0x0000001F_phys_0_eng_1_engtype_Copy",
            20.,
        );
        totals.add(
            "pid_3_luid_0x00000000_0x0000001F_phys_1_eng_0_engtype_3D",
            40.,
        );
        totals.add(
            "pid_4_luid_0x00000001_0x0000001F_phys_0_eng_0_engtype_3D",
            76.,
        );
        totals.add(
            "pid_6_luid_0x00000001_0x0000001F_phys_0_eng_0_engtype_3D",
            25.,
        );
        totals.add("_Total", 99.);
        totals.apply(&mut cards);
        assert_eq!(cards.map(|c| c.usage), [Some(50.), Some(100.), None]);
    }

    #[test]
    fn distinguishes_missing_memory_from_zero_and_rejects_unknown_instances() {
        let mut cards = cards();
        dedicated(&mut cards, "luid_0x00000000_0x0000001F_phys_0", 0.);
        dedicated(
            &mut cards,
            "luid_0x00000001_0x0000001F_phys_0",
            812_978_176.,
        );
        dedicated(&mut cards, "luid_0x00000001_0x0000001F_phys_1", 41.);
        dedicated(&mut cards, "luid_0x00000000_0x0000002F", 1.);
        dedicated(&mut cards, "luid_0x00000000_0x0000003F_phys_0", 1.);
        assert_eq!(cards.map(|c| c.used), [Some(0), Some(812_978_176), None]);
    }
}
