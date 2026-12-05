//! The Linux family's probe — Linux and Android (`collective.md` § The
//! measurer and the report, the target table).
//!
//! The parsers and the `statvfs` call are lifted from the maintainers'
//! reporter (`bins/fauna-fleet-reporter`, its `guest` role), recast in the
//! component's integer units. A file the platform refuses (an Android app may
//! not read `/proc/stat`) leaves its series out — never a zero.

use std::ffi::{CString, c_char};
use std::path::{Path, PathBuf};

use super::super::{Probe, Sample, sat_i64};

/// The machine-wide CPU counters of `/proc/stat`'s aggregate line, in clock
/// ticks, and the number of `cpuN` lines (CPUs online).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcStat {
    pub busy_ticks: u64,
    pub kernel_ticks: u64,
    pub online: u64,
}

/// Busy is every term but idle and iowait (guest time is already inside
/// user); kernel is system, irq and softirq.
pub fn parse_proc_stat(text: &str) -> Option<ProcStat> {
    let mut total = None;
    let mut online = 0u64;
    for line in text.lines() {
        let mut f = line.split_ascii_whitespace();
        let Some(head) = f.next() else { continue };
        if head == "cpu" {
            let v: Vec<u64> = f.take(8).map(|x| x.parse().unwrap_or(0)).collect();
            if v.len() < 4 {
                return None;
            }
            let g = |i: usize| v.get(i).copied().unwrap_or(0);
            let (user, nice, system, irq, softirq, steal) = (g(0), g(1), g(2), g(5), g(6), g(7));
            total = Some((
                user + nice + system + irq + softirq + steal,
                system + irq + softirq,
            ));
        } else if head.len() > 3
            && head.starts_with("cpu")
            && head[3..].bytes().all(|b| b.is_ascii_digit())
        {
            online += 1;
        }
    }
    let (busy_ticks, kernel_ticks) = total?;
    Some(ProcStat {
        busy_ticks,
        kernel_ticks,
        online,
    })
}

/// A `kB` field of `/proc/meminfo` or `/proc/<pid>/status`.
pub fn parse_kb_field(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let rest = l.strip_prefix(key)?.strip_prefix(':')?;
        rest.split_ascii_whitespace().next()?.parse().ok()
    })
}

/// `some avg10=<pct>` of `/proc/pressure/cpu` as parts per million, read as
/// a decimal without floating point.
pub fn parse_psi_some_avg10_ppm(text: &str) -> Option<i64> {
    let line = text.lines().find(|l| l.starts_with("some "))?;
    let v = line
        .split_ascii_whitespace()
        .find_map(|f| f.strip_prefix("avg10="))?;
    decimal_ppm_of_percent(v)
}

/// A percentage written as a decimal (`12.34`) in parts per million.
pub fn decimal_ppm_of_percent(s: &str) -> Option<i64> {
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    let whole: i64 = whole.parse().ok()?;
    let mut frac4 = 0i64;
    for (k, b) in frac.bytes().take(4).enumerate() {
        if !b.is_ascii_digit() {
            return None;
        }
        frac4 += i64::from(b - b'0') * 10i64.pow(3 - k as u32);
    }
    Some((whole * 10_000 + frac4).clamp(0, 1_000_000))
}

/// The sum of received and sent bytes over every interface but loopback.
pub fn parse_net_dev(text: &str) -> Option<(u64, u64)> {
    let mut rx = 0u64;
    let mut tx = 0u64;
    let mut any = false;
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if name.trim() == "lo" {
            continue;
        }
        let f: Vec<u64> = rest
            .split_ascii_whitespace()
            .map(|x| x.parse().unwrap_or(0))
            .collect();
        if f.len() >= 9 {
            rx = rx.saturating_add(f[0]);
            tx = tx.saturating_add(f[8]);
            any = true;
        }
    }
    any.then_some((rx, tx))
}

/// `utime + stime` of `/proc/<pid>/stat`, in clock ticks. The command field
/// may hold spaces, so fields are counted after its closing parenthesis.
pub fn parse_pid_stat_cpu_ticks(text: &str) -> Option<u64> {
    let after = &text[text.rfind(')')? + 1..];
    let f: Vec<&str> = after.split_ascii_whitespace().collect();
    // after ')': state(3) ppid pgrp session tty tpgid flags minflt cminflt
    // majflt cmajflt utime(14) stime(15) — indexes 11 and 12 here.
    let utime: u64 = f.get(11)?.parse().ok()?;
    let stime: u64 = f.get(12)?.parse().ok()?;
    Some(utime + stime)
}

/// The probe of the Linux family.
pub struct OsProbe {
    proc_root: PathBuf,
    sys_root: PathBuf,
    disk_path: PathBuf,
    ms_per_tick_num: u64,
    ms_per_tick_den: u64,
}

impl OsProbe {
    /// A probe of this machine, measuring the volume holding `disk_path`.
    pub fn new(disk_path: impl Into<PathBuf>) -> Self {
        let hz = clock_ticks_per_second();
        Self {
            proc_root: PathBuf::from("/proc"),
            sys_root: PathBuf::from("/sys"),
            disk_path: disk_path.into(),
            ms_per_tick_num: 1_000,
            ms_per_tick_den: hz,
        }
    }

    /// A probe reading a fixture tree instead of `/proc` and `/sys` (tests).
    pub fn with_roots(proc_root: &Path, sys_root: &Path, disk_path: &Path, hz: u64) -> Self {
        Self {
            proc_root: proc_root.to_owned(),
            sys_root: sys_root.to_owned(),
            disk_path: disk_path.to_owned(),
            ms_per_tick_num: 1_000,
            ms_per_tick_den: hz.max(1),
        }
    }

    fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.proc_root.join(rel)).ok()
    }

    fn ticks_ms(&self, ticks: u64) -> i64 {
        sat_i64(
            (u128::from(ticks) * u128::from(self.ms_per_tick_num)
                / u128::from(self.ms_per_tick_den))
            .try_into()
            .unwrap_or(u64::MAX),
        )
    }

    fn power(&self, out: &mut Sample) {
        let dir = self.sys_root.join("class/power_supply");
        let mut battery: Option<i64> = None;
        let mut mains_online: Option<bool> = None;
        let mut battery_discharging = false;
        if let Ok(entries) = std::fs::read_dir(&dir) {
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for p in paths {
                let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
                match kind.trim() {
                    "Battery" => {
                        if let Some(c) = std::fs::read_to_string(p.join("capacity"))
                            .ok()
                            .and_then(|s| s.trim().parse::<i64>().ok())
                        {
                            battery = Some((c * 10_000).clamp(0, 1_000_000));
                        }
                        let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
                        battery_discharging |= status.trim() == "Discharging";
                    }
                    "Mains" | "USB" | "USB_C" => {
                        let on = std::fs::read_to_string(p.join("online"))
                            .map(|s| s.trim() == "1")
                            .unwrap_or(false);
                        mains_online = Some(mains_online.unwrap_or(false) || on);
                    }
                    _ => {}
                }
            }
        }
        if let Some(b) = battery {
            out.set("power.battery_ppm", b);
        }
        // A machine with no battery runs on mains; with a battery, a supply
        // that says online, else the battery's own status, decides.
        let mains = match (battery, mains_online) {
            (None, _) => true,
            (Some(_), Some(on)) => on,
            (Some(_), None) => !battery_discharging,
        };
        out.set("power.mains", i64::from(mains));
    }
}

impl Probe for OsProbe {
    fn sample(&mut self, out: &mut Sample) {
        if let Some(s) = self.read("stat").as_deref().and_then(parse_proc_stat) {
            out.set("cpu.busy_ms", self.ticks_ms(s.busy_ticks));
            out.set("cpu.kernel_ms", self.ticks_ms(s.kernel_ticks));
            if s.online > 0 {
                out.set("cpu.online_m", sat_i64(s.online * 1_000));
            }
        } else if let Some(n) = online_from_sys(&self.sys_root) {
            out.set("cpu.online_m", sat_i64(n * 1_000));
        }
        if let Some(m) = self.read("meminfo") {
            if let Some(t) = parse_kb_field(&m, "MemTotal") {
                out.set("mem.total_kib", sat_i64(t));
            }
            if let Some(a) = parse_kb_field(&m, "MemAvailable") {
                out.set("mem.avail_kib", sat_i64(a));
            }
        }
        if let Some((size, free)) = disk_size_free(&self.disk_path) {
            out.set("disk.total_kib", sat_i64(size / 1024));
            out.set("disk.free_kib", sat_i64(free / 1024));
        }
        if let Some(p) = self
            .read("pressure/cpu")
            .as_deref()
            .and_then(parse_psi_some_avg10_ppm)
        {
            out.set("load.stalled_ppm", p);
        }
        if let Some((rx, tx)) = self.read("net/dev").as_deref().and_then(parse_net_dev) {
            out.set("net.rx_kib", sat_i64(rx / 1024));
            out.set("net.tx_kib", sat_i64(tx / 1024));
        }
        if let Some(t) = self
            .read("self/stat")
            .as_deref()
            .and_then(parse_pid_stat_cpu_ticks)
        {
            out.set("self.cpu_ms", self.ticks_ms(t));
        }
        if let Some(r) = self
            .read("self/status")
            .as_deref()
            .and_then(|s| parse_kb_field(s, "VmRSS"))
        {
            out.set("self.mem_kib", sat_i64(r));
        }
        self.power(out);
    }
}

fn online_from_sys(sys_root: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(sys_root.join("devices/system/cpu/online")).ok()?;
    let mut n = 0u64;
    for part in text.trim().split(',') {
        match part.split_once('-') {
            Some((a, b)) => n += b.parse::<u64>().ok()? - a.parse::<u64>().ok()? + 1,
            None => {
                part.parse::<u64>().ok()?;
                n += 1;
            }
        }
    }
    Some(n)
}

unsafe extern "C" {
    fn sysconf(name: i32) -> i64;
}

/// `_SC_CLK_TCK`, the same number on glibc, musl and bionic.
const SC_CLK_TCK: i32 = 2;

fn clock_ticks_per_second() -> u64 {
    // SAFETY: sysconf takes an integer and returns one; no memory is shared.
    let hz = unsafe { sysconf(SC_CLK_TCK) };
    if hz > 0 { hz as u64 } else { 100 }
}

/// The head of the 64-bit `struct statvfs` (glibc and bionic alike); `rest`
/// is room for the fields not read.
#[repr(C)]
struct StatVfs {
    f_bsize: u64,
    f_frsize: u64,
    f_blocks: u64,
    f_bfree: u64,
    f_bavail: u64,
    rest: [u8; 256],
}

unsafe extern "C" {
    fn statvfs(path: *const c_char, buf: *mut StatVfs) -> i32;
}

/// The volume holding `path`: its size and the bytes free to an unprivileged
/// user.
pub fn disk_size_free(path: &Path) -> Option<(u64, u64)> {
    if cfg!(not(target_pointer_width = "64")) {
        return None;
    }
    use std::os::unix::ffi::OsStrExt;
    let c = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut buf = StatVfs {
        f_bsize: 0,
        f_frsize: 0,
        f_blocks: 0,
        f_bfree: 0,
        f_bavail: 0,
        rest: [0; 256],
    };
    // SAFETY: `c` is NUL-terminated and `buf` is larger than the struct the
    // call writes.
    if unsafe { statvfs(c.as_ptr(), &mut buf) } != 0 {
        return None;
    }
    let unit = if buf.f_frsize != 0 {
        buf.f_frsize
    } else {
        buf.f_bsize
    };
    let _ = buf.f_bfree;
    Some((
        buf.f_blocks.saturating_mul(unit),
        buf.f_bavail.saturating_mul(unit),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_stat_gives_busy_kernel_and_online() {
        let text = "cpu  100 5 30 900 20 2 3 4 0 0\ncpu0 50 2 15 450 10 1 1 2 0 0\ncpu1 50 3 15 450 10 1 2 2 0 0\nintr 1\n";
        assert_eq!(
            parse_proc_stat(text),
            Some(ProcStat {
                busy_ticks: 100 + 5 + 30 + 2 + 3 + 4,
                kernel_ticks: 30 + 2 + 3,
                online: 2
            })
        );
        assert_eq!(parse_proc_stat("intr 1\n"), None);
    }

    #[test]
    fn meminfo_psi_net_and_self_parse() {
        let mem = "MemTotal:       16314004 kB\nMemFree: 1 kB\nMemAvailable:    9000000 kB\n";
        assert_eq!(parse_kb_field(mem, "MemTotal"), Some(16_314_004));
        assert_eq!(parse_kb_field(mem, "MemAvailable"), Some(9_000_000));
        assert_eq!(parse_kb_field(mem, "Mem"), None);
        let psi = "some avg10=12.34 avg60=1.00 avg300=0.50 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
        assert_eq!(parse_psi_some_avg10_ppm(psi), Some(123_400));
        assert_eq!(decimal_ppm_of_percent("100.00"), Some(1_000_000));
        assert_eq!(decimal_ppm_of_percent("0.5"), Some(5_000));
        let dev = "Inter-|   Receive\n face |bytes\n    lo: 999 1 0 0 0 0 0 0 999 1 0 0 0 0 0 0\n  eth0: 2048 10 0 0 0 0 0 0 4096 20 0 0 0 0 0 0\n";
        assert_eq!(parse_net_dev(dev), Some((2048, 4096)));
        let stat = "1234 (a (weird) name) S 1 1 1 0 -1 4194560 100 0 0 0 250 50 0 0 20 0 1 0";
        assert_eq!(parse_pid_stat_cpu_ticks(stat), Some(300));
    }

    #[test]
    fn a_fixture_tree_reads_and_a_refused_file_leaves_its_series_out() {
        let dir =
            std::env::temp_dir().join(format!("collective-row-7632-probe-{}", std::process::id()));
        let proc_root = dir.join("proc");
        let sys_root = dir.join("sys");
        std::fs::create_dir_all(proc_root.join("self")).unwrap();
        std::fs::create_dir_all(sys_root.join("class/power_supply/BAT0")).unwrap();
        std::fs::write(
            proc_root.join("meminfo"),
            "MemTotal: 100 kB\nMemAvailable: 40 kB\n",
        )
        .unwrap();
        std::fs::write(proc_root.join("self/status"), "VmRSS:\t  2048 kB\n").unwrap();
        std::fs::write(sys_root.join("class/power_supply/BAT0/type"), "Battery\n").unwrap();
        std::fs::write(sys_root.join("class/power_supply/BAT0/capacity"), "57\n").unwrap();
        std::fs::write(
            sys_root.join("class/power_supply/BAT0/status"),
            "Discharging\n",
        )
        .unwrap();
        let mut p = OsProbe::with_roots(&proc_root, &sys_root, &dir, 100);
        let mut s = Sample::default();
        p.sample(&mut s);
        assert_eq!(s.get("mem.total_kib"), Some(100));
        assert_eq!(s.get("self.mem_kib"), Some(2048));
        assert_eq!(s.get("power.battery_ppm"), Some(570_000));
        assert_eq!(s.get("power.mains"), Some(0));
        // No /proc/stat, no pressure, no net/dev: those series are absent.
        assert_eq!(s.get("cpu.busy_ms"), None);
        assert_eq!(s.get("load.stalled_ppm"), None);
        assert_eq!(s.get("net.rx_kib"), None);
        assert!(s.get("disk.total_kib").is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
