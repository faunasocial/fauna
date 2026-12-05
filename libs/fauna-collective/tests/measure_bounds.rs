//! The bounds of `collective.md` § The measurer and the report and § The
//! history, *Bound, with its basis*.

use fauna_cbor::Cid;
use fauna_collective::history::{Block, CELLS, Column, OpenBlock, Stat};
use fauna_collective::measure::{Class, Reporter, Sample};

/// A deterministic generator, so the test needs no random source.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    /// A non-zero second difference within ±63.
    fn small(&mut self) -> i64 {
        let m = (self.next() % 63) as i64 + 1;
        if self.next() & 1 == 0 { m } else { -m }
    }
}

/// The true worst case inside the envelope: 256 series all moving every
/// second with second differences within ±63, alternating zero and non-zero —
/// a lone zero costs two bytes, so about 1.5 bytes a value: at most 32 MiB a
/// node-day at one second.
#[test]
fn the_pathological_day_fits_the_ceiling() {
    let mut rng = Lcg(7);
    let mut worst = 0usize;
    for b in 0..3u64 {
        let columns = (0..256u64)
            .map(|series| {
                let mut v = 1_000_000_000i64 + series as i64;
                let mut delta = 0i64;
                let cells = (0..CELLS)
                    .map(|k| {
                        delta += if k > 0 && k % 2 == 0 { 0 } else { rng.small() };
                        v += delta;
                        Some(v)
                    })
                    .collect();
                Column {
                    series,
                    class: Class::Gauge,
                    stat: Stat::Value,
                    cells,
                }
            })
            .collect();
        let block = Block {
            node: [9; 32],
            step_s: 1,
            start_s: b * 600,
            table: Cid::of_dag_cbor(b"\x80"),
            columns,
            cell_count: CELLS,
        };
        worst = worst.max(block.encode().unwrap().len());
    }
    let per_day = worst * (86_400 / CELLS as usize);
    println!("pathological node-day at one second: {per_day} bytes");
    assert!(
        per_day > 30 * 1024 * 1024,
        "{per_day}: the series is not the worst case"
    );
    assert!(per_day <= 32 * 1024 * 1024, "{per_day} bytes a day");
}

/// The measurer, the report and the history together take at most 10 ms of
/// processor time per second on average (here: per one second's work, run
/// back to back).
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[test]
fn measuring_costs_under_ten_ms_a_second() {
    use fauna_collective::measure::Probe;
    use fauna_collective::measure::os::OsProbe;
    let mut probe = OsProbe::new("/");
    let mut reporter = Reporter::new(5_000);
    let mut first = Sample::default();
    probe.sample(&mut first);
    let cpu0 = first
        .get("self.cpu_ms")
        .expect("self.cpu_ms on this target");
    let mut ob: Option<OpenBlock> = None;
    let rounds = 300u64;
    for t in 0..rounds {
        let mut s = Sample::default();
        probe.sample(&mut s);
        let o = reporter.observe(t, &s);
        if let Some(r) = &o.report {
            std::hint::black_box(fauna_cbor::encode_canonical(r).unwrap());
        }
        let table = reporter.table().address();
        let open = ob.get_or_insert_with(|| OpenBlock::new([0; 32], 0, table));
        let classes: Vec<Class> = reporter.table().series().iter().map(|s| s.class).collect();
        std::hint::black_box(open.record(t, &o.values, |i| classes[i as usize]).unwrap());
    }
    let mut last = Sample::default();
    probe.sample(&mut last);
    let used = last.get("self.cpu_ms").unwrap() - cpu0;
    let per_second = used as f64 / rounds as f64;
    println!(
        "measuring: {used} ms of processor time over {rounds} seconds' work = {per_second:.2} ms a second"
    );
    assert!(used <= 10 * rounds as i64, "{per_second} ms a second");
}

/// The definition of success of the measurer's build: a node measures at one
/// second, on the second, for `COLLECTIVE_MEASURE_SECONDS` (default an hour),
/// and prints its own processor share, its report bytes a second and its
/// history bytes a day. Run by hand: `cargo test -p fauna-collective --test
/// measure_bounds -- --ignored --nocapture`.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[test]
#[ignore = "runs for an hour"]
fn a_node_measures_at_one_second_for_an_hour() {
    use fauna_collective::measure::Probe;
    use fauna_collective::measure::os::OsProbe;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let seconds: u64 = std::env::var("COLLECTIVE_MEASURE_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3_600);
    let mut probe = OsProbe::new("/");
    let mut reporter = Reporter::new(5_000);
    let mut open: Option<OpenBlock> = None;
    let mut report_bytes = 0u64;
    let mut sealed_bytes = 0u64;
    let mut sealed_seconds = 0u64;
    let mut journal_bytes = 0u64;
    let mut late_ms_max = 0u64;
    let mut cpu_first = None;
    let mut cpu_last = 0i64;
    let now_ms = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    };
    let begin = now_ms() / 1_000 + 1;
    for k in 0..seconds {
        let t = begin + k;
        let wait = (t * 1_000).saturating_sub(now_ms());
        std::thread::sleep(Duration::from_millis(wait));
        late_ms_max = late_ms_max.max(now_ms().saturating_sub(t * 1_000));
        let mut s = Sample::default();
        probe.sample(&mut s);
        let o = reporter.observe(t, &s);
        if let Some(r) = &o.report {
            report_bytes += fauna_cbor::encode_canonical(r).unwrap().len() as u64;
        }
        if let Some(c) = s.get("self.cpu_ms") {
            cpu_first.get_or_insert(c);
            cpu_last = c;
        }
        let table = reporter.table().address();
        let start = t - t % CELLS;
        let ob = open.get_or_insert_with(|| OpenBlock::new([0; 32], start, table));
        if !ob.holds(t) || ob.table != table {
            let b = ob.seal();
            sealed_bytes += b.encode().unwrap().len() as u64;
            sealed_seconds += CELLS;
            *ob = OpenBlock::new([0; 32], start, table);
        }
        let classes: Vec<Class> = reporter.table().series().iter().map(|s| s.class).collect();
        journal_bytes += ob
            .record(t, &o.values, |i| classes[i as usize])
            .unwrap()
            .len() as u64;
    }
    if let Some(ob) = &open {
        sealed_bytes += ob.seal().encode().unwrap().len() as u64;
        sealed_seconds += CELLS;
    }
    let cpu_ms = cpu_last - cpu_first.unwrap_or(cpu_last);
    let ms_per_s = cpu_ms as f64 / seconds as f64;
    let report_bps = report_bytes as f64 / seconds as f64;
    let history_per_day = sealed_bytes as f64 * 86_400.0 / sealed_seconds as f64;
    println!(
        "measured {seconds} s on the second (latest tick {late_ms_max} ms late): \
         own processor {cpu_ms} ms = {ms_per_s:.3} ms a second; \
         reports {report_bytes} B = {report_bps:.1} B a second; \
         history {history_per_day:.0} B a node-day (journal {journal_bytes} B); \
         series {}",
        reporter.table().len()
    );
    assert!(ms_per_s <= 10.0);
    assert!(report_bps <= 512.0);
    assert!(history_per_day <= 32.0 * 1024.0 * 1024.0);
}

/// The bytes a node-day of the recorded day below writes, as last measured.
/// A ratchet: the test fails when the figure grows past it by more than
/// [`RATCHET_MARGIN_PPM`], and when it shrinks by more — then lower this
/// constant to the printed figure, so a later regression cannot hide in the
/// gain.
const RECORDED_DAY_BYTES: u64 = 397_702;
const RATCHET_MARGIN_PPM: u64 = 20_000;

/// One tick of the recorded day, in component units: the processor ms a
/// second it stands for, and the gauges it holds.
struct Tick {
    busy_ms_s: i64,
    kernel_ms_s: i64,
    gauges: [(&'static str, i64); 4],
}

/// One recorded day of the maintainers' reporter (`tests/data/`, whose header
/// says what it is) turned into the series the measurer produces on Linux, at
/// one second, encoded through `OpenBlock` → `Block` after `measure::Reporter`,
/// and the bytes a node-day held as a ratchet (`collective.md` § The history,
/// *Bound, with its basis*). The broker ticked about every five seconds: a
/// counter is integrated second by second at the rate of the tick in effect,
/// a gauge holds the tick's value, and the seconds after a tick at which the
/// machine did not report are absent.
#[test]
fn a_recorded_day_of_the_maintainers_reporter_holds_its_ratchet() {
    const DAY: &str = include_str!("data/maintainers-day-2026-11-23.txt");
    // The recording machine's processors and memory, which the measurer reads
    // as constants.
    const ONLINE_M: i64 = 12_000;
    const MEM_TOTAL_KIB: i64 = 113_045_920;
    const GB_TENTH_KIB: i64 = 1024 * 1024 / 10;

    // (time in 0.1 s, the tick, or absent)
    let mut ticks: Vec<(u64, Option<Tick>)> = Vec::new();
    let (mut t_ds, mut mem, mut size, mut free, mut psi) = (0u64, 0i64, 0i64, 0i64, 0i64);
    for line in DAY.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split(' ').collect();
        t_ds += f[0].parse::<u64>().unwrap();
        if f[1] == "-" {
            ticks.push((t_ds, None));
            continue;
        }
        let n: Vec<i64> = f[1..].iter().map(|x| x.parse().unwrap()).collect();
        mem += n[2];
        size += n[3];
        free += n[4];
        psi += n[5];
        let tick = Tick {
            busy_ms_s: n[0] * 100,
            kernel_ms_s: n[1] * 10,
            gauges: [
                ("mem.avail_kib", mem * GB_TENTH_KIB),
                ("disk.total_kib", size * GB_TENTH_KIB),
                ("disk.free_kib", free * GB_TENTH_KIB),
                ("load.stalled_ppm", psi * 100),
            ],
        };
        ticks.push((t_ds, Some(tick)));
    }
    assert!(ticks.len() > 16_000, "{} ticks", ticks.len());
    let first_s = ticks[0].0.div_ceil(10);
    let last_s = ticks.last().unwrap().0 / 10;

    let mut reporter = Reporter::new(5_000);
    let mut open: Option<OpenBlock> = None;
    let (mut sealed_bytes, mut sealed_seconds) = (0u64, 0u64);
    let (mut busy_ms, mut kernel_ms) = (0i64, 0i64);
    let mut k = 0usize;
    for t in first_s..=last_s {
        while k + 1 < ticks.len() && ticks[k + 1].0 <= t * 10 {
            k += 1;
        }
        let mut s = Sample::default();
        if let Some(tick) = &ticks[k].1 {
            busy_ms += tick.busy_ms_s;
            kernel_ms += tick.kernel_ms_s;
            s.set("cpu.busy_ms", busy_ms);
            s.set("cpu.kernel_ms", kernel_ms);
            s.set("cpu.online_m", ONLINE_M);
            s.set("mem.total_kib", MEM_TOTAL_KIB);
            for (name, v) in tick.gauges {
                s.set(name, v);
            }
        }
        let o = reporter.observe(t, &s);
        let table = reporter.table().address();
        let start = t - t % CELLS;
        let ob = open.get_or_insert_with(|| OpenBlock::new([0; 32], start, table));
        if !ob.holds(t) || ob.table != table {
            sealed_bytes += ob.seal().encode().unwrap().len() as u64;
            sealed_seconds += CELLS;
            *ob = OpenBlock::new([0; 32], start, table);
        }
        let classes: Vec<Class> = reporter.table().series().iter().map(|s| s.class).collect();
        ob.record(t, &o.values, |i| classes[i as usize]).unwrap();
    }
    if let Some(ob) = &open {
        sealed_bytes += ob.seal().encode().unwrap().len() as u64;
        sealed_seconds += CELLS;
    }
    assert_eq!(
        reporter.table().len(),
        8,
        "the series the measurer produces"
    );
    let per_day = sealed_bytes * 86_400 / sealed_seconds;
    println!(
        "recorded day: {} s, {sealed_bytes} B in blocks = {per_day} B a node-day (ratchet {RECORDED_DAY_BYTES})",
        last_s + 1 - first_s
    );
    let margin = RECORDED_DAY_BYTES * RATCHET_MARGIN_PPM / 1_000_000;
    assert!(
        per_day <= RECORDED_DAY_BYTES + margin,
        "{per_day} B a node-day: the history grew past its ratchet {RECORDED_DAY_BYTES}"
    );
    assert!(
        per_day + margin >= RECORDED_DAY_BYTES,
        "{per_day} B a node-day: the history shrank — lower RECORDED_DAY_BYTES to {per_day}"
    );
}
