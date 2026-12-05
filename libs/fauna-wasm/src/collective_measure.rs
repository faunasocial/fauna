//! The collective's browser probe, filled from the web build's worker
//! (`docs/goal/architecture/collective.md` § The measurer and the report, the
//! target table's `web` row).
//!
//! The worker reads the browser's figures in its own language — the
//! processors it states, its origin's storage estimate, whether the page is
//! hidden, the battery and the connection where offered, when its one-second
//! tick was due and when it fired, its own workers' times per unit — and sets
//! them here as plain values, each call taking `undefined` where the browser
//! does not offer the figure. No browser API is read in Rust: the worker
//! passes values, so this binding adds no `web-sys` feature. The mapping to
//! the component's series is `fauna_collective::measure::browser` (shared,
//! natively tested); a figure left out here is left out of the node's series
//! table, never sent as a zero. The node takes the probe through
//! [`WasmBrowserFigures::probe`].

use fauna_collective::measure::browser::{
    BrowserFigures, BrowserProbe, fraction_ppm, gib_as_kib, whole,
};
use fauna_collective::measure::{Probe, Sample, as_map};
use wasm_bindgen::prelude::*;

/// The browser's figures, as the worker last read them.
#[wasm_bindgen]
#[derive(Clone, Debug, Default)]
pub struct WasmBrowserFigures {
    figures: BrowserFigures,
}

#[wasm_bindgen]
impl WasmBrowserFigures {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// `navigator.hardwareConcurrency`.
    #[wasm_bindgen(js_name = setProcessors)]
    pub fn set_processors(&mut self, n: Option<f64>) {
        self.figures.processors = n.and_then(whole).and_then(|n| u32::try_from(n).ok());
    }

    /// `navigator.storage.estimate()`'s `quota` and `usage`, in bytes.
    #[wasm_bindgen(js_name = setStorage)]
    pub fn set_storage(&mut self, quota: Option<f64>, usage: Option<f64>) {
        self.figures.storage_quota = quota.and_then(whole);
        self.figures.storage_usage = usage.and_then(whole);
    }

    /// `document.hidden` (in a worker, as the page last told it).
    #[wasm_bindgen(js_name = setHidden)]
    pub fn set_hidden(&mut self, hidden: Option<bool>) {
        self.figures.hidden = hidden;
    }

    /// The battery manager's `level` (0 to 1) and `charging`.
    #[wasm_bindgen(js_name = setBattery)]
    pub fn set_battery(&mut self, level: Option<f64>, charging: Option<bool>) {
        self.figures.battery_ppm = level.and_then(fraction_ppm);
        self.figures.charging = charging;
    }

    /// The connection's own signal that data is not metered, where offered
    /// (`!navigator.connection.saveData`).
    #[wasm_bindgen(js_name = setUnmetered)]
    pub fn set_unmetered(&mut self, unmetered: Option<bool>) {
        self.figures.unmetered = unmetered;
    }

    /// `navigator.deviceMemory`, in GiB.
    #[wasm_bindgen(js_name = setDeviceMemory)]
    pub fn set_device_memory(&mut self, gib: Option<f64>) {
        self.figures.device_mem_kib = gib.and_then(gib_as_kib);
    }

    /// When this second's tick was due and when it fired, in ms.
    #[wasm_bindgen(js_name = setTick)]
    pub fn set_tick(&mut self, due_ms: f64, fired_ms: f64) {
        self.figures.tick = whole(due_ms).zip(whole(fired_ms));
    }

    /// One running unit: its slot, the processor ms its worker timed, and its
    /// progress (0 to 1). A slot set again replaces its figures.
    #[wasm_bindgen(js_name = setUnit)]
    pub fn set_unit(&mut self, slot: u32, cpu_ms: f64, progress: f64) {
        let (Some(cpu_ms), Some(progress)) = (whole(cpu_ms), fraction_ppm(progress)) else {
            return;
        };
        let units = &mut self.figures.units;
        units.retain(|u| u.0 != slot);
        units.push((slot, cpu_ms, progress));
        units.sort_unstable_by_key(|u| u.0);
    }

    /// Drops every unit's figures (the units ended).
    #[wasm_bindgen(js_name = clearUnits)]
    pub fn clear_units(&mut self) {
        self.figures.units.clear();
    }

    /// What the probe would report now, as `{series: value}` — the worker's
    /// own check of what it measures.
    pub fn sample(&self) -> Result<JsValue, JsValue> {
        let mut s = Sample::default();
        self.probe().sample(&mut s);
        let map = as_map(&s);
        serde_wasm_bindgen::to_value(&map).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

impl WasmBrowserFigures {
    /// The probe the node registers, with the figures as last set.
    pub fn probe(&self) -> BrowserProbe {
        BrowserProbe {
            figures: self.figures.clone(),
        }
    }
}
