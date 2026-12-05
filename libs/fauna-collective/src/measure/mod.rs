//! The measurer and the report (`collective.md` § The measurer and the
//! report).
//!
//! A sample is a set of named integer series, read once a second on the
//! second. Each series has a class (`counter` or `gauge`), a unit and a
//! `quantum`: a gauge is reported when it has moved by its quantum since the
//! value last sent, a counter whenever it moved. The report carries only what
//! changed; a second in which nothing moved sends nothing, and after
//! `quiet_ms` of that one report with empty lists says the node is still
//! measuring. A series the platform refuses is left out — never sent as a
//! zero.

#[cfg(not(target_arch = "wasm32"))]
pub mod os;

pub mod browser;

use std::collections::BTreeMap;

use fauna_cbor::Cid;
use serde::{Deserialize, Serialize};

/// A series' class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Class {
    Counter,
    Gauge,
}

/// One series of a node's table: `{name, unit, class, quantum}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    pub unit: String,
    pub class: Class,
    pub quantum: u64,
}

impl Series {
    pub fn new(name: &str, unit: &str, class: Class, quantum: u64) -> Self {
        Self {
            name: name.to_owned(),
            unit: unit.to_owned(),
            class,
            quantum,
        }
    }
}

/// The component's own series, by name; per-unit series are
/// `unit.<slot>.<suffix>` with the suffixes of [`UNIT_SERIES`].
pub const COMPONENT_SERIES: &[(&str, &str, Class, u64)] = &[
    ("cpu.busy_ms", "ms", Class::Counter, 1),
    ("cpu.kernel_ms", "ms", Class::Counter, 1),
    ("cpu.online_m", "m", Class::Gauge, 1),
    ("mem.total_kib", "kib", Class::Gauge, 1024),
    ("mem.avail_kib", "kib", Class::Gauge, 16 * 1024),
    ("disk.total_kib", "kib", Class::Gauge, 1024),
    ("disk.free_kib", "kib", Class::Gauge, 64 * 1024),
    ("load.stalled_ppm", "ppm", Class::Gauge, 10_000),
    ("power.mains", "flag", Class::Gauge, 1),
    ("power.battery_ppm", "ppm", Class::Gauge, 10_000),
    ("net.unmetered", "flag", Class::Gauge, 1),
    ("net.rx_kib", "kib", Class::Counter, 1),
    ("net.tx_kib", "kib", Class::Counter, 1),
    ("cond.away", "flag", Class::Gauge, 1),
    ("self.cpu_ms", "ms", Class::Counter, 1),
    ("self.mem_kib", "kib", Class::Gauge, 1024),
];

/// The per-unit suffixes, under `unit.<slot>.`.
pub const UNIT_SERIES: &[(&str, &str, Class, u64)] = &[
    ("cpu_ms", "ms", Class::Counter, 1),
    ("mem_kib", "kib", Class::Gauge, 1024),
    ("disk_kib", "kib", Class::Gauge, 64 * 1024),
    ("progress_ppm", "ppm", Class::Gauge, 10_000),
];

/// The definition of a component or per-unit series by name.
pub fn component(name: &str) -> Option<Series> {
    if let Some(&(n, u, c, q)) = COMPONENT_SERIES.iter().find(|s| s.0 == name) {
        return Some(Series::new(n, u, c, q));
    }
    let rest = name.strip_prefix("unit.")?;
    let (slot, suffix) = rest.rsplit_once('.')?;
    if slot.is_empty() || slot.contains('.') {
        return None;
    }
    UNIT_SERIES
        .iter()
        .find(|s| s.0 == suffix)
        .map(|&(_, u, c, q)| Series::new(name, u, c, q))
}

/// One second's reading: series names and values, plus the definitions of a
/// domain's own (`x.<domain>.`) series the probe declares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub values: Vec<(String, i64)>,
    pub declared: Vec<Series>,
}

impl Sample {
    pub fn set(&mut self, name: &str, v: i64) {
        if let Some(e) = self.values.iter_mut().find(|e| e.0 == name) {
            e.1 = v;
        } else {
            self.values.push((name.to_owned(), v));
        }
    }

    /// Declares a domain's own series; names outside `x.<domain>.` are
    /// ignored.
    pub fn declare(&mut self, s: Series) {
        if s.name.starts_with("x.") && !self.declared.iter().any(|d| d.name == s.name) {
            self.declared.push(s);
        }
    }

    pub fn get(&self, name: &str) -> Option<i64> {
        self.values.iter().find(|e| e.0 == name).map(|e| e.1)
    }

    pub fn names(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.values.iter().map(|e| e.0.as_str()).collect();
        v.sort_unstable();
        v
    }
}

/// What a probe reads once a second.
pub trait Probe {
    fn sample(&mut self, out: &mut Sample);
}

/// The figures a phone shell or a browser forwards in `Input::Conditions`,
/// each absent when the platform does not give it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Conditions {
    pub mains: Option<bool>,
    pub battery_ppm: Option<u32>,
    pub unmetered: Option<bool>,
    pub away: Option<bool>,
    pub mem_total_kib: Option<u64>,
    pub mem_avail_kib: Option<u64>,
}

impl Conditions {
    pub fn apply(&self, out: &mut Sample) {
        if let Some(m) = self.mains {
            out.set("power.mains", i64::from(m));
        }
        if let Some(b) = self.battery_ppm {
            out.set("power.battery_ppm", i64::from(b.min(1_000_000)));
        }
        if let Some(u) = self.unmetered {
            out.set("net.unmetered", i64::from(u));
        }
        if let Some(a) = self.away {
            out.set("cond.away", i64::from(a));
        }
        if let Some(t) = self.mem_total_kib {
            out.set("mem.total_kib", sat_i64(t));
        }
        if let Some(a) = self.mem_avail_kib {
            out.set("mem.avail_kib", sat_i64(a));
        }
    }
}

pub(crate) fn sat_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// `load.stalled_ppm` where the platform gives no load figure: the lateness of
/// the node's own one-second tick, as parts per million of the second.
pub fn tick_lateness_ppm(scheduled_ms: u64, fired_ms: u64) -> i64 {
    let late = fired_ms.saturating_sub(scheduled_ms).min(1_000);
    (late * 1_000) as i64
}

/// `load.stalled_ppm` where the platform states the processor queue rather
/// than a share of time (Windows: the queue at an instant; the Apple family:
/// the one-minute run queue against the processors online): the share of the
/// last [`QueueShare::WINDOW`] one-second samples in which runnable work was
/// waiting for a processor, as parts per million — fewer while the window
/// first fills.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueueShare {
    /// The last samples, newest in bit 0; a set bit is a second something
    /// waited.
    bits: u16,
    /// How many samples the window holds, at most `WINDOW`.
    held: u8,
}

impl QueueShare {
    pub const WINDOW: u8 = 10;

    /// Takes this second's sample and returns the share.
    pub fn push(&mut self, waiting: bool) -> i64 {
        let mask = (1u16 << Self::WINDOW) - 1;
        self.bits = ((self.bits << 1) | u16::from(waiting)) & mask;
        self.held = (self.held + 1).min(Self::WINDOW);
        i64::from(self.bits.count_ones()) * 1_000_000 / i64::from(self.held)
    }
}

/// A node's series table. It only grows while the node runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeriesTable {
    series: Vec<Series>,
}

impl SeriesTable {
    pub fn from_series(series: Vec<Series>) -> Self {
        Self { series }
    }

    pub fn series(&self) -> &[Series] {
        &self.series
    }

    pub fn len(&self) -> usize {
        self.series.len()
    }

    pub fn is_empty(&self) -> bool {
        self.series.is_empty()
    }

    pub fn index_of(&self, name: &str) -> Option<u64> {
        self.series
            .iter()
            .position(|s| s.name == name)
            .map(|p| p as u64)
    }

    fn push(&mut self, s: Series) -> u64 {
        self.series.push(s);
        (self.series.len() - 1) as u64
    }

    /// The canonical DAG-CBOR array of the table, in index order.
    pub fn canonical(&self) -> Vec<u8> {
        fauna_cbor::encode_canonical(&self.series).expect("a series table always encodes")
    }

    /// The table's content address.
    pub fn address(&self) -> Cid {
        Cid::of_dag_cbor(&self.canonical())
    }

    /// The first 8 bytes of the digest of the table's address — what a
    /// `report` and a `hello` carry.
    pub fn id(&self) -> [u8; 8] {
        table_id(&self.address())
    }

    /// Whether `shorter` is this table's beginning (a longer table has the
    /// shorter as its beginning).
    pub fn extends(&self, shorter: &SeriesTable) -> bool {
        self.series.starts_with(&shorter.series)
    }
}

/// A `Vec<u8>` written as a CBOR byte string (not an array of integers),
/// with no dependency beyond serde.
mod byte_string {
    use serde::de::{Error, SeqAccess, Visitor};
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(v)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a byte string")
            }
            fn visit_bytes<E: Error>(self, v: &[u8]) -> Result<Vec<u8>, E> {
                Ok(v.to_vec())
            }
            fn visit_byte_buf<E: Error>(self, v: Vec<u8>) -> Result<Vec<u8>, E> {
                Ok(v)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, _: A) -> Result<Vec<u8>, A::Error> {
                Err(A::Error::custom("an array where a byte string belongs"))
            }
        }
        d.deserialize_bytes(V)
    }
}

pub fn table_id(address: &Cid) -> [u8; 8] {
    let d = address.digest();
    let mut id = [0u8; 8];
    id.copy_from_slice(&d[..8]);
    id
}

/// The body of a `report` message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub seq: u64,
    pub t: u64,
    #[serde(with = "byte_string")]
    pub table: Vec<u8>,
    pub i: Vec<u64>,
    pub v: Vec<i64>,
}

/// The answer to a `report_sync` request: the table and a whole reading.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportSync {
    #[serde(with = "byte_string")]
    pub table: Vec<u8>,
    pub series: Vec<Series>,
    pub seq: u64,
    pub t: u64,
    pub v: Vec<i64>,
}

/// What one second's observation produced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Observed {
    /// The report to send, if any.
    pub report: Option<Report>,
    /// This second's values by series index, for the history's open block.
    pub values: Vec<(u64, i64)>,
    /// Whether the table grew this second (store it by its address).
    pub table_grew: bool,
    /// Names no definition was found for; left out.
    pub unknown: Vec<String>,
}

/// The sending side: the node's own series table and what it last sent.
#[derive(Clone, Debug)]
pub struct Reporter {
    table: SeriesTable,
    sent: Vec<Option<i64>>,
    current: Vec<Option<i64>>,
    seq: u64,
    last_send_t: Option<u64>,
    quiet_s: u64,
}

impl Reporter {
    pub fn new(quiet_ms: u64) -> Self {
        Self {
            table: SeriesTable::default(),
            sent: Vec::new(),
            current: Vec::new(),
            seq: 0,
            last_send_t: None,
            quiet_s: (quiet_ms / 1_000).max(1),
        }
    }

    pub fn table(&self) -> &SeriesTable {
        &self.table
    }

    /// Takes second `t`'s sample and returns what changed.
    pub fn observe(&mut self, t: u64, sample: &Sample) -> Observed {
        let mut obs = Observed::default();
        let mut names: Vec<&(String, i64)> = sample.values.iter().collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        for cur in self.current.iter_mut() {
            *cur = None;
        }
        let mut i = Vec::new();
        let mut v = Vec::new();
        for (name, value) in names {
            let idx = match self.table.index_of(name) {
                Some(idx) => idx,
                None => {
                    let def = component(name)
                        .or_else(|| sample.declared.iter().find(|d| &d.name == name).cloned());
                    let Some(def) = def else {
                        obs.unknown.push(name.clone());
                        continue;
                    };
                    obs.table_grew = true;
                    self.sent.push(None);
                    self.current.push(None);
                    self.table.push(def)
                }
            };
            let k = idx as usize;
            self.current[k] = Some(*value);
            obs.values.push((idx, *value));
            let s = &self.table.series()[k];
            let moved = match (self.sent[k], s.class) {
                (None, _) => true,
                (Some(last), Class::Counter) => last != *value,
                (Some(last), Class::Gauge) => {
                    let q = s.quantum.max(1);
                    (i128::from(*value) - i128::from(last)).unsigned_abs() >= u128::from(q)
                }
            };
            if moved {
                self.sent[k] = Some(*value);
                i.push(idx);
                v.push(*value);
            }
        }
        obs.values.sort_unstable();
        let mut order: Vec<usize> = (0..i.len()).collect();
        order.sort_by_key(|&p| i[p]);
        let (i, v): (Vec<u64>, Vec<i64>) = order.into_iter().map(|p| (i[p], v[p])).unzip();
        let quiet_due = self
            .last_send_t
            .is_none_or(|last| t.saturating_sub(last) >= self.quiet_s);
        if !i.is_empty() || quiet_due {
            self.seq += 1;
            self.last_send_t = Some(t);
            obs.report = Some(Report {
                seq: self.seq,
                t,
                table: self.table.id().to_vec(),
                i,
                v,
            });
        }
        obs
    }

    /// The whole reading, answering a `report_sync`. A series not read in the
    /// latest second carries the last value sent.
    pub fn sync(&self, t: u64) -> ReportSync {
        ReportSync {
            table: self.table.id().to_vec(),
            series: self.table.series().to_vec(),
            seq: self.seq,
            t,
            v: self
                .current
                .iter()
                .zip(&self.sent)
                .map(|(c, s)| c.or(*s).unwrap_or(0))
                .collect(),
        }
    }
}

/// What a receiver did with a report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Received {
    /// Applied; the series' values now held, by index (only those changed).
    Applied(Vec<(u64, i64)>),
    /// A gap in `seq`, an unknown table or an index past it: ask `report_sync`.
    NeedSync,
    /// An old `seq`: dropped.
    Stale,
}

/// The receiving side for one sender.
#[derive(Clone, Debug, Default)]
pub struct ReportReceiver {
    table: Option<([u8; 8], SeriesTable)>,
    values: Vec<Option<i64>>,
    last_seq: Option<u64>,
}

impl ReportReceiver {
    pub fn table(&self) -> Option<&SeriesTable> {
        self.table.as_ref().map(|t| &t.1)
    }

    pub fn value(&self, idx: u64) -> Option<i64> {
        self.values.get(idx as usize).copied().flatten()
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }

    pub fn on_report(&mut self, r: &Report) -> Received {
        if self.last_seq.is_some_and(|last| r.seq <= last) {
            return Received::Stale;
        }
        let Some((id, table)) = &self.table else {
            return Received::NeedSync;
        };
        if id.as_slice() != r.table.as_slice()
            || self.last_seq.is_some_and(|last| r.seq != last + 1)
            || r.i.len() != r.v.len()
            || r.i.iter().any(|&k| k as usize >= table.len())
        {
            return Received::NeedSync;
        }
        self.last_seq = Some(r.seq);
        let mut changed = Vec::new();
        for (&k, &v) in r.i.iter().zip(&r.v) {
            self.values[k as usize] = Some(v);
            changed.push((k, v));
        }
        Received::Applied(changed)
    }

    /// Applies a sync answer; refused when its table does not hash to the id it
    /// names or its values do not cover the table.
    pub fn on_sync(&mut self, s: &ReportSync) -> Result<(), SyncError> {
        let table = SeriesTable::from_series(s.series.clone());
        if table.id().as_slice() != s.table.as_slice() {
            return Err(SyncError::TableMismatch);
        }
        if s.v.len() != table.len() {
            return Err(SyncError::Length);
        }
        if self.last_seq.is_some_and(|last| s.seq < last) {
            return Err(SyncError::Stale);
        }
        self.values = s.v.iter().map(|v| Some(*v)).collect();
        self.table = Some((table.id(), table));
        self.last_seq = Some(s.seq);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    #[error("the sync's series do not hash to its table id")]
    TableMismatch,
    #[error("the sync's values do not cover its table")]
    Length,
    #[error("the sync is older than the reports already applied")]
    Stale,
}

/// One sample's worth of named values as a map, for tests and probes.
pub fn as_map(s: &Sample) -> BTreeMap<&str, i64> {
    s.values.iter().map(|(n, v)| (n.as_str(), *v)).collect()
}

#[cfg(test)]
mod tests;
