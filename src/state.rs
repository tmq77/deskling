use crate::{
    clean::{self, Candidate, Report, Scan},
    gpu::Gpu,
    metrics::Sample,
    portrait::{Character, Scene},
    sensors::{Kind, Temperature},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

pub const SIZES: [u32; 4] = [168, 236, 298, 370];
pub const PAGE: usize = 4;

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub who: Character,
    pub size: usize,
    pub quiet: bool,
    // Center bottom in virtual screen coordinates keeps the feet in place.
    pub anchor: Option<(i32, i32)>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            who: Character::Xingling,
            size: 1,
            quiet: false,
            anchor: None,
        }
    }
}
impl Settings {
    fn path() -> Option<PathBuf> {
        Some(
            PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
                .join("Deskling")
                .join("settings.json"),
        )
    }
    pub fn load() -> Self {
        let mut s: Self = Self::path()
            .and_then(|p| fs::read(p).ok())
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default();
        s.size = s.size.min(SIZES.len() - 1);
        s
    }
    pub fn save(&self) -> std::io::Result<()> {
        if let Some(p) = Self::path() {
            fs::create_dir_all(p.parent().unwrap())?;
            let pending = p.with_extension("tmp");
            fs::write(&pending, serde_json::to_vec_pretty(self)?)?;
            fs::rename(pending, p)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Tab {
    #[default]
    Monitor,
    Clean,
    Looks,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    #[default]
    Normal,
    Cpu,
    Gpu,
    Memory,
    Low,
}

#[derive(Default)]
pub struct Monitor {
    pub data: VecDeque<Sample>,
    pub metric: usize,
    pub state: Load,
    pub temperatures: Vec<Temperature>,
    pub temperature_page: Option<usize>,
    pub adapter: Option<u64>,
    pub discontinued: bool,
    streak: [u8; 4],
}

impl Monitor {
    pub fn feed(&mut self, s: Sample) {
        let gpu = s
            .gpus
            .iter()
            .filter_map(|g| g.usage)
            .fold(0.0_f32, f32::max);
        if !s.gpus.is_empty() && !s.gpus.iter().any(|g| Some(g.id) == self.adapter) {
            self.adapter = s.gpus.iter().max_by_key(|g| g.capacity).map(|g| g.id);
        }
        if s.gpus.is_empty() && self.metric >= 4 {
            self.metric = 0
        }
        for (n, high) in self.streak.iter_mut().zip([
            s.cpu >= 85.,
            s.memory >= 88.,
            s.cpu < 8. && gpu < 10. && s.memory < 81.,
            gpu >= 85.,
        ]) {
            *n = if high { n.saturating_add(1) } else { 0 }
        }
        self.state = if self.streak[1] >= 4 || (self.state == Load::Memory && s.memory >= 81.) {
            Load::Memory
        } else if self.streak[3] >= 5 || (self.state == Load::Gpu && gpu >= 70.) {
            Load::Gpu
        } else if self.streak[0] >= 5 || (self.state == Load::Cpu && s.cpu >= 70.) {
            Load::Cpu
        } else if self.streak[2] >= 60
            || (self.state == Load::Low && s.cpu < 15. && gpu < 20. && s.memory < 81.)
        {
            Load::Low
        } else {
            Load::Normal
        };
        if self.data.len() == 60 {
            self.data.pop_front();
        }
        self.data.push_back(s);
        self.filter_aliases();
    }
    pub fn gpu<'a>(&self, s: &'a Sample) -> Option<&'a Gpu> {
        s.gpus.iter().find(|g| Some(g.id) == self.adapter)
    }
    pub fn next_adapter(&mut self) {
        let Some(s) = self.data.back() else { return };
        if let Some(index) = s.gpus.iter().position(|g| Some(g.id) == self.adapter) {
            self.adapter = Some(s.gpus[(index + 1) % s.gpus.len()].id)
        }
    }
    pub fn set_temperatures(&mut self, readings: Vec<Temperature>) {
        self.temperatures = readings;
        self.filter_aliases();
    }
    fn filter_aliases(&mut self) {
        // Some drivers publish a second, temperature-only alias for the same
        // GPU. Keep true same-model cards as well as temperature-only hardware.
        if let Some(s) = self.data.back() {
            self.temperatures.retain(|r| {
                r.kind != Kind::Gpu
                    || s.gpus.iter().any(|g| Some(g.id) == r.gpu_id)
                    || !s.gpus.iter().any(|g| g.name == r.name)
            });
        }
        if self.temperatures.is_empty() {
            self.temperature_page = None
        } else if let Some(page) = self.temperature_page.as_mut() {
            *page = (*page).min((self.temperatures.len() - 1) / 3);
        }
    }
    pub fn hottest(&self, kind: Kind) -> Option<f32> {
        self.temperatures
            .iter()
            .filter(|r| r.kind == kind && (kind != Kind::Gpu || r.gpu_id == self.adapter))
            .map(|r| r.celsius)
            .reduce(f32::max)
    }
    pub fn status(&self) -> &'static str {
        if self.discontinued {
            return "采样已中断";
        }
        if self.data.is_empty() {
            return "正在采集数据";
        }
        match self.state {
            Load::Cpu => "CPU 持续繁忙",
            Load::Gpu => "GPU 持续繁忙",
            Load::Memory => "内存占用偏高",
            Load::Low => "系统低负载",
            _ => "运行平稳",
        }
    }
}

type JobResult = Result<Outcome, String>;
enum Outcome {
    Scanned(Scan),
    Recycled(Report),
}
struct Job {
    rx: Receiver<JobResult>,
    stop: Arc<AtomicBool>,
    recycling: bool,
}

#[derive(Default)]
pub struct Cleanup {
    pub root: Option<PathBuf>,
    pub list: Vec<Candidate>,
    pub checked: Vec<bool>,
    pub offset: usize,
    pub detail: Option<usize>,
    pub note: String,
    pub summary: Option<Report>,
    job: Option<Job>,
}

impl Cleanup {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn selected(&self) -> impl Iterator<Item = &Candidate> {
        self.list
            .iter()
            .zip(&self.checked)
            .filter_map(|(f, &on)| on.then_some(f))
    }
    fn begin(
        &mut self,
        recycling: bool,
        work: impl FnOnce(&AtomicBool) -> JobResult + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.job = Some(Job {
            rx,
            stop: stop.clone(),
            recycling,
        });
        self.list.clear();
        self.checked.clear();
        self.detail = None;
        self.summary = None;
        self.offset = 0;
        self.note = if recycling {
            "正在移入回收站…"
        } else {
            "只读扫描中…"
        }
        .into();
        thread::spawn(move || {
            let _ = tx.send(work(&stop));
        });
    }
    pub fn scan(&mut self, root: PathBuf) {
        if self.busy() {
            return;
        }
        self.root = Some(root.clone());
        self.begin(false, move |stop| {
            clean::scan(&root, stop).map(Outcome::Scanned)
        });
    }
    pub fn confirmed(&mut self) {
        let items: Vec<_> = self.selected().cloned().collect();
        if self.busy() || items.is_empty() {
            return;
        }
        self.begin(true, move |stop| {
            clean::recycle(&items, stop).map(Outcome::Recycled)
        });
    }
    pub fn cancel(&mut self) {
        if let Some(job) = &self.job {
            job.stop.store(true, Ordering::Relaxed);
            self.note = if job.recycling {
                "正在停止，已移入的文件仍在回收站"
            } else {
                "正在停止扫描…"
            }
            .into();
        }
    }
    pub fn page(&mut self, change: i32) {
        let last = self.list.len().saturating_sub(1) / PAGE;
        self.offset = (self.offset / PAGE)
            .saturating_add_signed(change as isize)
            .min(last)
            * PAGE;
    }
    pub fn poll(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        let outcome = match job.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("后台任务意外结束，请重新扫描".into()),
        };
        self.job = None;
        self.note = match outcome {
            Ok(Outcome::Scanned(s)) if s.cancelled => "已取消扫描，未改动文件".into(),
            Ok(Outcome::Scanned(s)) => {
                self.list = s.items;
                self.checked = vec![false; self.list.len()];
                format!(
                    "{} 项缓存 · 跳过 {} 项{}",
                    self.list.len(),
                    s.skipped,
                    if s.truncated {
                        " · 已达扫描上限"
                    } else {
                        ""
                    }
                )
            }
            Ok(Outcome::Recycled(r)) => {
                let title = format!(
                    "{}移入 {} 项 · 跳过 {} 项",
                    if r.cancelled { "已停止 · " } else { "" },
                    r.moved,
                    r.skipped
                );
                self.summary = Some(r);
                title
            }
            Err(msg) => msg,
        };
        true
    }
}

#[derive(Default)]
pub struct Model {
    pub moves: bool,
    pub playing: Option<Scene>,
    pub settings: Settings,
    pub monitor: Monitor,
    pub clean: Cleanup,
    pub tab: Tab,
    pub save_failed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dual_gpu(usage: f32) -> Sample {
        Sample {
            gpus: vec![
                Gpu {
                    id: 7,
                    name: "A".into(),
                    capacity: Some(1 << 30),
                    usage: Some(usage),
                    ..Default::default()
                },
                Gpu {
                    id: 9,
                    name: "B".into(),
                    capacity: Some(8 << 30),
                    usage: Some(0.),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }
    #[test]
    fn gpu_pressure_includes_unselected_cards_and_resists_spikes() {
        let mut m = Monitor::default();
        for _ in 0..4 {
            m.feed(dual_gpu(99.))
        }
        assert_eq!(m.adapter, Some(9));
        assert_eq!(m.state, Load::Normal);
        m.feed(dual_gpu(85.));
        assert_eq!(m.state, Load::Gpu);
        m.feed(dual_gpu(70.));
        assert_eq!(m.state, Load::Gpu);
        for _ in 0..65 {
            m.feed(dual_gpu(35.))
        }
        assert_eq!(m.state, Load::Normal);
        for _ in 0..60 {
            m.feed(dual_gpu(4.))
        }
        assert_eq!(m.state, Load::Low);
    }
    #[test]
    fn temperature_and_history_follow_adapter_across_reordering_and_removal() {
        let mut m = Monitor::default();
        m.feed(dual_gpu(24.));
        let reading = |id, name: &str, celsius| Temperature {
            kind: Kind::Gpu,
            name: name.into(),
            celsius,
            gpu_id: Some(id),
        };
        m.set_temperatures(vec![
            reading(10, "A", 41.),
            reading(7, "A", 40.),
            reading(9, "B", 62.),
        ]);
        assert_eq!(m.temperatures.len(), 2);
        assert_eq!(m.hottest(Kind::Gpu), Some(62.));
        assert_eq!(m.hottest(Kind::Cpu), None);
        m.next_adapter();
        let mut next = dual_gpu(8.);
        next.gpus.reverse();
        m.feed(next.clone());
        assert_eq!(m.hottest(Kind::Gpu), Some(40.));
        assert_eq!(m.gpu(&m.data[0]).unwrap().usage, Some(24.));
        assert_eq!(m.gpu(&m.data[1]).unwrap().usage, Some(8.));
        next.gpus.pop();
        m.feed(next);
        assert_eq!(m.adapter, Some(9));
        m.temperature_page = Some(0);
        m.set_temperatures(Vec::new());
        assert_eq!(m.hottest(Kind::Gpu), None);
        assert_eq!(m.temperature_page, None);
    }
    #[test]
    fn load_needs_sustained_pressure_and_recovers_below_lower_threshold() {
        let mut m = Monitor::default();
        let sample = |cpu, memory| Sample {
            cpu,
            memory,
            ..Default::default()
        };
        m.feed(sample(98., 95.));
        assert_eq!(m.state, Load::Normal);
        for _ in 0..5 {
            m.feed(sample(90., 55.))
        }
        assert_eq!(m.state, Load::Cpu);
        m.feed(sample(80., 65.));
        assert_eq!(m.state, Load::Cpu);
        for _ in 0..4 {
            m.feed(sample(90., 92.))
        }
        assert_eq!(m.state, Load::Memory);
        for _ in 0..80 {
            m.feed(sample(2., 36.))
        }
        assert_eq!(m.state, Load::Low);
        assert_eq!(m.data.len(), 60);
    }
    #[test]
    fn preferences_have_no_external_asset_path() {
        let cfg: Settings = serde_json::from_str(r#"{"who":"Juzi","size":2}"#).unwrap();
        assert_eq!(cfg.who, Character::Juzi);
        assert!(serde_json::from_str::<Settings>(r#"{"who":"external.png"}"#).is_err());
    }
}
