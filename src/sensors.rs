//! Optional temperatures. A missing, invalid or late driver response does not
//! become a zero reading, and never delays the normal one-second samples.
mod cpu;
mod disk;

use std::{
    mem::size_of,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Wdk::Graphics::Direct3D::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Cpu,
    Gpu,
    Disk,
}

#[derive(Clone, Debug)]
pub struct Temperature {
    pub kind: Kind,
    pub name: String,
    pub celsius: f32,
    pub gpu_id: Option<u64>,
}

// Reject unsupported hardware sentinels (including zero, 0x7fff and -32768)
// and implausible values for a desktop PC.
fn valid(c: f32) -> bool {
    c > 0.0 && c <= 130.0
}

const INTERVAL: Duration = Duration::from_secs(8);
const TIMEOUT: Duration = Duration::from_secs(2);

pub fn start() -> Receiver<Vec<Temperature>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        // One fixed worker per source. A wedged WMI service or storage driver
        // cannot strand other sensors or create additional threads on retries.
        let (results, replies) = mpsc::channel();
        let sources = [cpu::read as fn() -> Vec<Temperature>, gpu, disk::read];
        let workers = sources.map(|read| {
            let (trigger, tick) = mpsc::sync_channel(1);
            let results = results.clone();
            thread::spawn(move || {
                while let Ok(start) = tick.recv() {
                    if results.send((start, read())).is_err() {
                        break;
                    }
                }
            });
            trigger
        });
        drop(results);
        loop {
            let now = Instant::now();
            let mut pending = workers.iter().filter(|w| w.try_send(now).is_ok()).count();
            let mut sample = Vec::new();
            while pending > 0 && now.elapsed() < TIMEOUT {
                let Ok((stamp, rows)) = replies.recv_timeout(TIMEOUT.saturating_sub(now.elapsed()))
                else {
                    break;
                };
                if stamp == now {
                    pending -= 1;
                    sample.extend(rows);
                }
            }
            sample.sort_by_key(|s: &Temperature| s.kind as u8);
            if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(sample) {
                break;
            }
            thread::sleep(INTERVAL.saturating_sub(now.elapsed()));
        }
    });
    rx
}

fn gpu() -> Vec<Temperature> {
    crate::gpu::adapters()
        .into_iter()
        .filter_map(|adapter| {
            let id = adapter.id;
            let mut open = D3DKMT_OPENADAPTERFROMLUID::default();
            open.AdapterLuid.LowPart = id as u32;
            open.AdapterLuid.HighPart = (id >> 32) as i32;
            let mut perf = D3DKMT_ADAPTER_PERFDATA::default();
            // SAFETY: Windows receives initialized structs of the declared sizes.
            // The handle is closed once even if the driver lacks this query.
            unsafe {
                if D3DKMTOpenAdapterFromLuid(&mut open) < 0 {
                    return None;
                }
                let mut query = D3DKMT_QUERYADAPTERINFO {
                    hAdapter: open.hAdapter,
                    Type: KMTQAITYPE_ADAPTERPERFDATA,
                    pPrivateDriverData: (&raw mut perf).cast(),
                    PrivateDriverDataSize: size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
                };
                let result = D3DKMTQueryAdapterInfo(&mut query);
                D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
                    hAdapter: open.hAdapter,
                });
                if result < 0 {
                    return None;
                }
            }
            // WDDM reports the main GPU sensor in tenths of a degree Celsius.
            let celsius = perf.Temperature as f32 / 10.0;
            valid(celsius).then_some(Temperature {
                kind: Kind::Gpu,
                name: adapter.name,
                celsius,
                gpu_id: Some(id),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_and_impossible_temperatures() {
        for n in [-32768.0, 0.0, -1.0, 255.0, f32::NAN, f32::INFINITY] {
            assert!(!valid(n));
        }
        assert!(valid(43.5));
    }
}
