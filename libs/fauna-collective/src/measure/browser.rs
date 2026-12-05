//! The browser's probe — what a page may read of the machine
//! (`collective.md` § The measurer and the report, the target table, the
//! `web` row).
//!
//! The web build's worker reads the browser's figures in its own language
//! (the processors it states, its origin's storage estimate, whether the page
//! is hidden, the battery and connection where offered, its own workers'
//! times) and hands them here; this turns them into the component's series.
//! The mapping lives in the crate so its list is pinned by a native test; the
//! binding that fills [`BrowserFigures`] from a worker belongs to the web
//! build (`libs/fauna-wasm`).

use super::{Probe, Sample, sat_i64, tick_lateness_ppm};

/// What the worker last read; each absent where the browser does not offer it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserFigures {
    /// `navigator.hardwareConcurrency`.
    pub processors: Option<u32>,
    /// The origin's storage quota and what is used of it, in bytes.
    pub storage_quota: Option<u64>,
    pub storage_usage: Option<u64>,
    /// The page hidden.
    pub hidden: Option<bool>,
    /// The battery, where offered: level in parts per million, charging.
    pub battery_ppm: Option<u32>,
    pub charging: Option<bool>,
    /// The connection's own "save data"/metered signal, where offered.
    pub unmetered: Option<bool>,
    /// The device memory the browser states, in KiB, where offered.
    pub device_mem_kib: Option<u64>,
    /// When this second's tick was due and when it fired (ms).
    pub tick: Option<(u64, u64)>,
    /// Per running unit: slot, processor ms its worker timed, progress ppm.
    pub units: Vec<(u32, u64, u32)>,
}

/// A browser figure, which reaches Rust as a double, as whole non-negative
/// units; a value the browser should never give (not finite, negative) is left
/// out rather than turned into a zero.
pub fn whole(x: f64) -> Option<u64> {
    // `as` saturates at u64::MAX for a finite value above it.
    (x.is_finite() && x >= 0.0).then(|| x.round() as u64)
}

/// A browser fraction (the battery's level, a unit's progress, 0 to 1) in
/// parts per million, clamped to 0..=1.
pub fn fraction_ppm(x: f64) -> Option<u32> {
    x.is_finite()
        .then(|| (x.clamp(0.0, 1.0) * 1_000_000.0).round() as u32)
}

/// `navigator.deviceMemory`, in GiB, as KiB.
pub fn gib_as_kib(x: f64) -> Option<u64> {
    whole(x * 1024.0 * 1024.0)
}

/// The series the browser probe may produce.
pub const WEB_SERIES: &[&str] = &[
    "cond.away",
    "cpu.online_m",
    "disk.free_kib",
    "disk.total_kib",
    "load.stalled_ppm",
    "mem.total_kib",
    "net.unmetered",
    "power.battery_ppm",
    "power.mains",
];

/// A probe whose figures the web build's worker sets before each second.
#[derive(Clone, Debug, Default)]
pub struct BrowserProbe {
    pub figures: BrowserFigures,
}

impl Probe for BrowserProbe {
    fn sample(&mut self, out: &mut Sample) {
        let f = &self.figures;
        if let Some(n) = f.processors.filter(|n| *n > 0) {
            out.set("cpu.online_m", i64::from(n) * 1_000);
        }
        if let Some(q) = f.storage_quota {
            out.set("disk.total_kib", sat_i64(q / 1024));
            if let Some(u) = f.storage_usage {
                out.set("disk.free_kib", sat_i64(q.saturating_sub(u) / 1024));
            }
        }
        if let Some(h) = f.hidden {
            out.set("cond.away", i64::from(h));
        }
        if let Some(b) = f.battery_ppm {
            out.set("power.battery_ppm", i64::from(b.min(1_000_000)));
        }
        if let Some(c) = f.charging {
            out.set("power.mains", i64::from(c));
        }
        if let Some(u) = f.unmetered {
            out.set("net.unmetered", i64::from(u));
        }
        if let Some(m) = f.device_mem_kib {
            out.set("mem.total_kib", sat_i64(m));
        }
        if let Some((due, fired)) = f.tick {
            out.set("load.stalled_ppm", tick_lateness_ppm(due, fired));
        }
        for &(slot, cpu_ms, progress) in &f.units {
            out.set(&format!("unit.{slot}.cpu_ms"), sat_i64(cpu_ms));
            out.set(
                &format!("unit.{slot}.progress_ppm"),
                i64::from(progress.min(1_000_000)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_browser_produces_the_web_list_and_nothing_else() {
        let mut p = BrowserProbe {
            figures: BrowserFigures {
                processors: Some(8),
                storage_quota: Some(10 * 1024 * 1024),
                storage_usage: Some(1024 * 1024),
                hidden: Some(false),
                battery_ppm: Some(800_000),
                charging: Some(true),
                unmetered: Some(true),
                device_mem_kib: Some(8 * 1024 * 1024),
                tick: Some((1_000, 1_030)),
                units: vec![],
            },
        };
        let mut s = Sample::default();
        p.sample(&mut s);
        assert_eq!(s.names(), WEB_SERIES);
        assert_eq!(s.get("disk.free_kib"), Some(9 * 1024));
        assert_eq!(s.get("load.stalled_ppm"), Some(30_000));
    }

    #[test]
    fn a_browser_double_is_read_as_whole_units_or_left_out() {
        assert_eq!(whole(4.0), Some(4));
        assert_eq!(whole(2.6), Some(3));
        assert_eq!(whole(-1.0), None);
        assert_eq!(whole(f64::NAN), None);
        assert_eq!(whole(f64::INFINITY), None);
        assert_eq!(whole(1e30), Some(u64::MAX));
        assert_eq!(fraction_ppm(0.8), Some(800_000));
        assert_eq!(fraction_ppm(1.5), Some(1_000_000));
        assert_eq!(fraction_ppm(-0.1), Some(0));
        assert_eq!(fraction_ppm(f64::NAN), None);
        assert_eq!(gib_as_kib(0.5), Some(512 * 1024));
        assert_eq!(gib_as_kib(-8.0), None);
    }

    #[test]
    fn what_a_browser_does_not_offer_is_left_out() {
        let mut p = BrowserProbe {
            figures: BrowserFigures {
                processors: Some(4),
                units: vec![(2, 150, 500_000)],
                ..Default::default()
            },
        };
        let mut s = Sample::default();
        p.sample(&mut s);
        assert_eq!(
            s.names(),
            ["cpu.online_m", "unit.2.cpu_ms", "unit.2.progress_ppm"]
        );
        // Every name it gives is one the reporter knows.
        assert!(
            s.names()
                .iter()
                .all(|n| super::super::component(n).is_some())
        );
    }
}
