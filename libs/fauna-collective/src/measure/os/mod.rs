//! `measure::os` — the operating system's own figures, for every native
//! target in three families (`collective.md` § The measurer and the report):
//! the Linux family (Linux and Android), the Apple family (macOS and iOS) and
//! Windows.

#[cfg(any(target_os = "linux", target_os = "android"))]
pub mod linux;

#[cfg(any(target_os = "linux", target_os = "android"))]
pub use linux::OsProbe;

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod apple;

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use apple::OsProbe;

/// The Windows probe; its pure half is compiled everywhere for its tests.
#[cfg(any(windows, test))]
pub mod windows;

#[cfg(windows)]
pub use windows::OsProbe;

/// The series the Linux family's probe must produce on a Linux machine
/// (nest, linux, tui and cli on Linux) — `net.unmetered` and `cond.away` come
/// from the host as `Conditions`, and `power.battery_ppm` only where a battery
/// is.
pub const LINUX_SERIES: &[&str] = &[
    "cpu.busy_ms",
    "cpu.kernel_ms",
    "cpu.online_m",
    "disk.free_kib",
    "disk.total_kib",
    "load.stalled_ppm",
    "mem.avail_kib",
    "mem.total_kib",
    "net.rx_kib",
    "net.tx_kib",
    "power.mains",
    "self.cpu_ms",
    "self.mem_kib",
];

/// The series the Apple family's probe must produce on a Mac (tui on macOS,
/// macos) — as on Linux, `net.unmetered` and `cond.away` come from the host
/// as `Conditions`, and `power.battery_ppm` only where a battery is.
pub const APPLE_MACOS_SERIES: &[&str] = &[
    "cpu.busy_ms",
    "cpu.kernel_ms",
    "cpu.online_m",
    "disk.free_kib",
    "disk.total_kib",
    "load.stalled_ppm",
    "mem.avail_kib",
    "mem.total_kib",
    "net.rx_kib",
    "net.tx_kib",
    "power.mains",
    "self.cpu_ms",
    "self.mem_kib",
];

/// The series the Apple family's probe produces on iOS, the part the sandbox
/// answers; `mem.*`, `power.*`, `net.unmetered` and `cond.away` arrive from
/// the shell as `Conditions`, `load.stalled_ppm` as tick lateness.
pub const APPLE_IOS_SERIES: &[&str] = &[
    "cpu.online_m",
    "disk.free_kib",
    "disk.total_kib",
    "self.cpu_ms",
    "self.mem_kib",
];

/// The series the Windows probe must produce (tui on Windows, windows) — as
/// on Linux, `net.unmetered` and `cond.away` come from the host as
/// `Conditions`, and `power.battery_ppm` only where a battery is.
pub const WINDOWS_SERIES: &[&str] = &[
    "cpu.busy_ms",
    "cpu.kernel_ms",
    "cpu.online_m",
    "disk.free_kib",
    "disk.total_kib",
    "load.stalled_ppm",
    "mem.avail_kib",
    "mem.total_kib",
    "net.rx_kib",
    "net.tx_kib",
    "power.mains",
    "self.cpu_ms",
    "self.mem_kib",
];

#[cfg(all(test, any(target_os = "linux", target_os = "macos", windows)))]
mod tests {
    use super::*;
    use crate::measure::{Probe, Sample};

    #[cfg(target_os = "linux")]
    const THIS_TARGET: &[&str] = LINUX_SERIES;
    #[cfg(target_os = "macos")]
    const THIS_TARGET: &[&str] = APPLE_MACOS_SERIES;
    #[cfg(windows)]
    const THIS_TARGET: &[&str] = WINDOWS_SERIES;

    #[test]
    fn this_machine_produces_its_targets_pinned_list() {
        let mut p = OsProbe::new("/");
        let mut s = Sample::default();
        p.sample(&mut s);
        let mut names = s.names();
        names.retain(|n| *n != "power.battery_ppm");
        assert_eq!(names, THIS_TARGET);
    }
}
