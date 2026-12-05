//! The Apple family's probe — macOS and iOS (`collective.md` § The measurer
//! and the report, the target table).
//!
//! The processor, memory and `statfs` readers are lifted from the
//! maintainers' reporter (`bins/fauna-fleet-reporter`, its `guest` role's
//! macOS readers), recast in the component's integer units; every call is
//! declared here, no crate. On macOS the probe reads every component series
//! (`net.unmetered` and `cond.away` come from the host as `Conditions`, as on
//! Linux); on iOS only the part the sandbox answers — the process's own
//! figures, the disk and the processors online — and the shell hands the
//! rest as `Conditions`. A call the platform refuses leaves its series out —
//! never a zero.

use std::ffi::{CString, c_char, c_void};
use std::path::{Path, PathBuf};

use super::super::{Probe, QueueShare, Sample, sat_i64};

/// Which part of the platform the probe reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// The whole machine: macOS.
    Machine,
    /// What an app's sandbox answers: iOS (and the iOS path tested on macOS).
    Sandbox,
}

/// Whether `vm.loadavg`'s one-minute run queue holds more runnable work than
/// the processors online — this second's sample of [`QueueShare`], which makes
/// `load.stalled_ppm` the share of the last ten seconds in which work waited
/// for a processor. The Apple family states no instantaneous runnable count
/// (`getloadavg(3)`, `sysctl(3)`'s `vm.loadavg`: the run queue averaged over
/// the last 1, 5 and 15 minutes), so the sample reads the least damped of the
/// three, and the share lags a change of load by the average's minute.
pub fn run_queue_waiting(load_fixpt: u32, fscale: u64, online: u64) -> Option<bool> {
    if fscale == 0 || online == 0 {
        return None;
    }
    Some(u128::from(load_fixpt) > u128::from(online) * u128::from(fscale))
}

/// The machine-wide processor counters summed over every CPU of
/// `host_processor_info`'s load rows (user, system, idle, nice ticks each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuTicks {
    pub busy: u64,
    pub kernel: u64,
}

/// Busy is user, nice and system; kernel is system — macOS counts no
/// interrupt time and no steal.
pub fn sum_cpu_load_rows(vals: &[u32], ncpu: usize) -> Option<CpuTicks> {
    const MAX: usize = 4;
    const USER: usize = 0;
    const SYSTEM: usize = 1;
    const NICE: usize = 3;
    if ncpu == 0 || vals.len() < ncpu * MAX {
        return None;
    }
    let mut t = CpuTicks { busy: 0, kernel: 0 };
    for row in vals.as_chunks::<MAX>().0.iter().take(ncpu) {
        let (user, system, nice) = (
            u64::from(row[USER]),
            u64::from(row[SYSTEM]),
            u64::from(row[NICE]),
        );
        t.busy += user + nice + system;
        t.kernel += system;
    }
    Some(t)
}

/// `<net/route.h>` `RTM_IFINFO2`, the message type of `if_msghdr2`.
const RTM_IFINFO2: u8 = 0x12;
/// `<net/if_types.h>` `IFT_LOOP`.
const IFT_LOOP: u8 = 0x18;
/// `<net/if.h>` `IFF_LOOPBACK`.
const IFF_LOOPBACK: u32 = 0x8;

/// The received and sent bytes summed over every interface but loopback, from
/// the `NET_RT_IFLIST2` routing-socket dump: a run of messages, each headed by
/// its length, version and type; an `if_msghdr2` carries `ifm_flags` at 8 and
/// its `if_data64` at 32, whose `ifi_type` is at 0, `ifi_ibytes` at 64 and
/// `ifi_obytes` at 72.
pub fn parse_iflist2(buf: &[u8]) -> Option<(u64, u64)> {
    let u32_at = |m: &[u8], o: usize| -> Option<u32> {
        Some(u32::from_ne_bytes(m.get(o..o + 4)?.try_into().ok()?))
    };
    let u64_at = |m: &[u8], o: usize| -> Option<u64> {
        Some(u64::from_ne_bytes(m.get(o..o + 8)?.try_into().ok()?))
    };
    let mut rx = 0u64;
    let mut tx = 0u64;
    let mut any = false;
    let mut at = 0usize;
    while at + 4 <= buf.len() {
        let len = usize::from(u16::from_ne_bytes([buf[at], buf[at + 1]]));
        if len < 4 || at + len > buf.len() {
            break;
        }
        let m = &buf[at..at + len];
        if m[3] == RTM_IFINFO2 && len >= 32 + 80 {
            let flags = u32_at(m, 8)?;
            let ifi_type = m[32];
            if ifi_type != IFT_LOOP && flags & IFF_LOOPBACK == 0 {
                rx = rx.saturating_add(u64_at(m, 32 + 64)?);
                tx = tx.saturating_add(u64_at(m, 32 + 72)?);
            }
            any = true;
        }
        at += len;
    }
    any.then_some((rx, tx))
}

/// The probe of the Apple family.
pub struct OsProbe {
    reach: Reach,
    disk_path: PathBuf,
    host: u32,
    ms_per_tick_den: u64,
    page_size: u64,
    queue: QueueShare,
}

impl OsProbe {
    /// A probe of this device, measuring the volume holding `disk_path`: the
    /// whole machine on macOS, the sandbox's part on iOS.
    pub fn new(disk_path: impl Into<PathBuf>) -> Self {
        let reach = if cfg!(target_os = "macos") {
            Reach::Machine
        } else {
            Reach::Sandbox
        };
        Self::with_reach(disk_path, reach)
    }

    /// A probe reading the given part of the platform (tests read the iOS
    /// path on macOS).
    pub fn with_reach(disk_path: impl Into<PathBuf>, reach: Reach) -> Self {
        // SAFETY: plain libSystem calls taking and returning integers; the
        // host port is taken once and kept.
        let (host, hz, page) =
            unsafe { (mach_host_self(), sysconf(SC_CLK_TCK), sysconf(SC_PAGESIZE)) };
        Self {
            reach,
            disk_path: disk_path.into(),
            host,
            ms_per_tick_den: if hz > 0 { hz as u64 } else { 100 },
            page_size: if page > 0 { page as u64 } else { 16_384 },
            queue: QueueShare::default(),
        }
    }

    fn ticks_ms(&self, ticks: u64) -> i64 {
        sat_i64(
            (u128::from(ticks) * 1_000 / u128::from(self.ms_per_tick_den))
                .try_into()
                .unwrap_or(u64::MAX),
        )
    }

    /// Per CPU, the load rows of `host_processor_info`, summed.
    fn cpu_ticks(&self) -> Option<CpuTicks> {
        let mut ncpu: u32 = 0;
        let mut info: *mut i32 = std::ptr::null_mut();
        let mut cnt: u32 = 0;
        // SAFETY: on success the kernel hands back `cnt` integers that this
        // function copies and then deallocates.
        let kr = unsafe {
            host_processor_info(
                self.host,
                PROCESSOR_CPU_LOAD_INFO,
                &mut ncpu,
                &mut info,
                &mut cnt,
            )
        };
        if kr != 0 || info.is_null() {
            return None;
        }
        // SAFETY: `info` holds `cnt` integers until it is deallocated below.
        let vals: Vec<u32> = (0..cnt as usize)
            .map(|i| unsafe { *info.add(i) } as u32)
            .collect();
        // SAFETY: the region the kernel allocated in this task, by its size.
        unsafe {
            vm_deallocate(
                mach_task_self_,
                info as usize,
                cnt as usize * std::mem::size_of::<i32>(),
            );
        }
        sum_cpu_load_rows(&vals, ncpu as usize)
    }

    /// `hw.memsize`, and free plus inactive pages of `host_statistics64` —
    /// the reporter's figure of the memory available.
    fn mem(&self) -> Option<(u64, u64)> {
        let total = sysctl_by_name::<u64>(c"hw.memsize")?;
        let mut vm = [0u32; VM_STATISTICS64_INTS];
        let mut count = VM_STATISTICS64_INTS as u32;
        // SAFETY: the kernel fills at most `count` integer_t of the buffer.
        let kr = unsafe {
            host_statistics64(
                self.host,
                HOST_VM_INFO64,
                vm.as_mut_ptr().cast(),
                &mut count,
            )
        };
        if kr != 0 || total == 0 {
            return None;
        }
        // `vm_statistics64`: free_count, active_count, inactive_count first.
        let avail = (u64::from(vm[0]) + u64::from(vm[2])).saturating_mul(self.page_size);
        Some((total, avail))
    }

    fn interface_bytes(&self) -> Option<(u64, u64)> {
        let mut mib = [CTL_NET, PF_ROUTE, 0, 0, NET_RT_IFLIST2, 0];
        let mut len = 0usize;
        // SAFETY: a null buffer asks for the size the dump needs.
        let rc = unsafe {
            sysctl(
                mib.as_mut_ptr(),
                6,
                std::ptr::null_mut(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 || len == 0 {
            return None;
        }
        // Room for an interface appearing between the two calls.
        let mut buf = vec![0u8; len + 4096];
        let mut len = buf.len();
        // SAFETY: sysctl writes at most `len` bytes and stores the count.
        let rc = unsafe {
            sysctl(
                mib.as_mut_ptr(),
                6,
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 {
            return None;
        }
        buf.truncate(len);
        parse_iflist2(&buf)
    }

    fn stalled_ppm(&mut self, online: Option<u64>) -> Option<i64> {
        let la = sysctl_by_name::<LoadAvg>(c"vm.loadavg")?;
        let waiting = run_queue_waiting(la.ldavg[0], la.fscale.max(0) as u64, online?)?;
        Some(self.queue.push(waiting))
    }
}

impl Probe for OsProbe {
    fn sample(&mut self, out: &mut Sample) {
        let online = sysctl_by_name::<i32>(c"hw.activecpu")
            .filter(|&n| n > 0)
            .map(|n| n as u64);
        if let Some(n) = online {
            out.set("cpu.online_m", sat_i64(n * 1_000));
        }
        if let Some((size, free)) = disk_size_free(&self.disk_path) {
            out.set("disk.total_kib", sat_i64(size / 1024));
            out.set("disk.free_kib", sat_i64(free / 1024));
        }
        if let Some(ms) = self_cpu_ms() {
            out.set("self.cpu_ms", ms);
        }
        if let Some(r) = self_resident_bytes() {
            out.set("self.mem_kib", sat_i64(r / 1024));
        }
        if self.reach == Reach::Sandbox {
            return;
        }
        if let Some(t) = self.cpu_ticks() {
            out.set("cpu.busy_ms", self.ticks_ms(t.busy));
            out.set("cpu.kernel_ms", self.ticks_ms(t.kernel));
        }
        if let Some((total, avail)) = self.mem() {
            out.set("mem.total_kib", sat_i64(total / 1024));
            out.set("mem.avail_kib", sat_i64(avail / 1024));
        }
        if let Some(p) = self.stalled_ppm(online) {
            out.set("load.stalled_ppm", p);
        }
        if let Some((rx, tx)) = self.interface_bytes() {
            out.set("net.rx_kib", sat_i64(rx / 1024));
            out.set("net.tx_kib", sat_i64(tx / 1024));
        }
        #[cfg(target_os = "macos")]
        power::sample(out);
    }
}

/// A fixed-size value read through `sysctlbyname`, or `None` where the
/// kernel has none or answers a different size.
fn sysctl_by_name<T: Copy + Default>(name: &std::ffi::CStr) -> Option<T> {
    let mut v = T::default();
    let mut len = std::mem::size_of::<T>();
    // SAFETY: the kernel stores at most `len` bytes into `v`.
    let rc = unsafe {
        sysctlbyname(
            name.as_ptr(),
            (&mut v as *mut T).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0 && len == std::mem::size_of::<T>()).then_some(v)
}

/// The process's user plus system time, in milliseconds (`getrusage`).
fn self_cpu_ms() -> Option<i64> {
    let mut ru = Rusage::default();
    // SAFETY: getrusage fills exactly a `struct rusage`.
    if unsafe { getrusage(RUSAGE_SELF, &mut ru) } != 0 {
        return None;
    }
    let us = |TimeVal { tv_sec, tv_usec }: TimeVal| {
        tv_sec.max(0) as u64 * 1_000_000 + tv_usec.max(0) as u64
    };
    Some(sat_i64((us(ru.ru_utime) + us(ru.ru_stime)) / 1_000))
}

/// The process's resident bytes (`task_info`'s `MACH_TASK_BASIC_INFO`).
fn self_resident_bytes() -> Option<u64> {
    let mut info = [0u32; MACH_TASK_BASIC_INFO_INTS];
    let mut count = MACH_TASK_BASIC_INFO_INTS as u32;
    // SAFETY: the kernel fills at most `count` natural_t of the buffer.
    let kr = unsafe {
        task_info(
            mach_task_self_,
            MACH_TASK_BASIC_INFO,
            info.as_mut_ptr().cast(),
            &mut count,
        )
    };
    if kr != 0 {
        return None;
    }
    // `mach_task_basic_info` (4-byte packed): virtual_size at 0,
    // resident_size at 8.
    Some(u64::from(info[2]) | (u64::from(info[3]) << 32))
}

/// The volume holding `path`: its size and the bytes free to an unprivileged
/// user (`statfs`).
pub fn disk_size_free(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st = StatFs {
        f_bsize: 0,
        f_iosize: 0,
        f_blocks: 0,
        f_bfree: 0,
        f_bavail: 0,
        rest: [0; 4096],
    };
    // SAFETY: statfs fills at most a `struct statfs`, which the buffer outsizes.
    if unsafe { statfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let _ = (st.f_iosize, st.f_bfree);
    let b = u64::from(st.f_bsize);
    Some((st.f_blocks.saturating_mul(b), st.f_bavail.saturating_mul(b)))
}

/// `power.mains` and `power.battery_ppm` from the platform's power source
/// state (IOKit's power-source calls; macOS only — iOS hands them as
/// `Conditions`).
#[cfg(target_os = "macos")]
mod power {
    use super::super::super::Sample;
    use std::ffi::{c_char, c_void};

    type CfRef = *const c_void;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPSCopyPowerSourcesInfo() -> CfRef;
        fn IOPSCopyPowerSourcesList(blob: CfRef) -> CfRef;
        fn IOPSGetPowerSourceDescription(blob: CfRef, ps: CfRef) -> CfRef;
        fn IOPSGetProvidingPowerSourceType(blob: CfRef) -> CfRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: CfRef);
        fn CFArrayGetCount(a: CfRef) -> isize;
        fn CFArrayGetValueAtIndex(a: CfRef, i: isize) -> CfRef;
        fn CFDictionaryGetValue(d: CfRef, key: CfRef) -> CfRef;
        fn CFNumberGetValue(n: CfRef, kind: isize, out: *mut c_void) -> u8;
        fn CFStringGetCString(s: CfRef, buf: *mut c_char, len: isize, encoding: u32) -> u8;
        fn CFStringCreateWithCString(alloc: CfRef, s: *const c_char, encoding: u32) -> CfRef;
    }

    const UTF8: u32 = 0x0800_0100;
    const CF_NUMBER_SINT64: isize = 4;

    /// A CF string's text, at most 63 bytes.
    unsafe fn text(s: CfRef) -> Option<String> {
        if s.is_null() {
            return None;
        }
        let mut buf = [0 as c_char; 64];
        // SAFETY (caller): `s` is a CFString; the call writes at most 64 bytes.
        if unsafe { CFStringGetCString(s, buf.as_mut_ptr(), 64, UTF8) } == 0 {
            return None;
        }
        // SAFETY: CFStringGetCString NUL-terminated the buffer.
        Some(
            unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    unsafe fn number(d: CfRef, key: CfRef) -> Option<i64> {
        // SAFETY (caller): `d` is a CFDictionary and `key` a CFString.
        let n = unsafe { CFDictionaryGetValue(d, key) };
        if n.is_null() {
            return None;
        }
        let mut v: i64 = 0;
        // SAFETY: the value is a CFNumber; the call writes one i64.
        (unsafe { CFNumberGetValue(n, CF_NUMBER_SINT64, (&mut v as *mut i64).cast()) } != 0)
            .then_some(v)
    }

    /// `battery_ppm` is the first internal battery's current over maximum
    /// capacity; `mains` is the providing source being AC power — and a
    /// machine whose state names no source runs on mains.
    pub fn mains_and_battery(
        providing: Option<&str>,
        battery: Option<(i64, i64)>,
    ) -> (bool, Option<i64>) {
        let ppm = battery
            .filter(|&(_, max)| max > 0)
            .map(|(cur, max)| (cur.max(0) * 1_000_000 / max).clamp(0, 1_000_000));
        let mains = match providing {
            Some(t) => t == "AC Power",
            None => true,
        };
        (mains, ppm)
    }

    pub fn sample(out: &mut Sample) {
        // SAFETY: each Copy result is released below; Get results are borrowed
        // from the blob and used only while it lives.
        unsafe {
            let blob = IOPSCopyPowerSourcesInfo();
            if blob.is_null() {
                return;
            }
            let providing = text(IOPSGetProvidingPowerSourceType(blob));
            let mut battery = None;
            let list = IOPSCopyPowerSourcesList(blob);
            if !list.is_null() {
                let k_type = CFStringCreateWithCString(std::ptr::null(), c"Type".as_ptr(), UTF8);
                let k_cur =
                    CFStringCreateWithCString(std::ptr::null(), c"Current Capacity".as_ptr(), UTF8);
                let k_max =
                    CFStringCreateWithCString(std::ptr::null(), c"Max Capacity".as_ptr(), UTF8);
                for i in 0..CFArrayGetCount(list) {
                    let d = IOPSGetPowerSourceDescription(blob, CFArrayGetValueAtIndex(list, i));
                    if d.is_null() {
                        continue;
                    }
                    if text(CFDictionaryGetValue(d, k_type)).as_deref() != Some("InternalBattery") {
                        continue;
                    }
                    if let (Some(c), Some(m)) = (number(d, k_cur), number(d, k_max)) {
                        battery = Some((c, m));
                        break;
                    }
                }
                for k in [k_type, k_cur, k_max] {
                    if !k.is_null() {
                        CFRelease(k);
                    }
                }
                CFRelease(list);
            }
            CFRelease(blob);
            let (mains, ppm) = mains_and_battery(providing.as_deref(), battery);
            if let Some(b) = ppm {
                out.set("power.battery_ppm", b);
            }
            out.set("power.mains", i64::from(mains));
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn mains_follows_the_providing_source_and_battery_is_a_share() {
            assert_eq!(mains_and_battery(Some("AC Power"), None), (true, None));
            assert_eq!(
                mains_and_battery(Some("Battery Power"), Some((57, 100))),
                (false, Some(570_000))
            );
            assert_eq!(mains_and_battery(None, Some((10, 0))), (true, None));
            assert_eq!(mains_and_battery(Some("UPS Power"), None), (false, None));
        }
    }
}

const SC_CLK_TCK: i32 = 3;
const SC_PAGESIZE: i32 = 29;
const PROCESSOR_CPU_LOAD_INFO: i32 = 2;
const HOST_VM_INFO64: i32 = 4;
/// `HOST_VM_INFO64_COUNT`: `struct vm_statistics64` is 152 bytes.
const VM_STATISTICS64_INTS: usize = 38;
const MACH_TASK_BASIC_INFO: u32 = 20;
/// `MACH_TASK_BASIC_INFO_COUNT`: 48 bytes.
const MACH_TASK_BASIC_INFO_INTS: usize = 12;
const RUSAGE_SELF: i32 = 0;
const CTL_NET: i32 = 4;
const PF_ROUTE: i32 = 17;
const NET_RT_IFLIST2: i32 = 6;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TimeVal {
    tv_sec: i64,
    tv_usec: i32,
}

/// `struct rusage`: the two times, then fourteen `long`s not read.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rusage {
    ru_utime: TimeVal,
    ru_stime: TimeVal,
    rest: [i64; 14],
}

/// `struct loadavg`: three fixed-point averages and their scale.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct LoadAvg {
    ldavg: [u32; 3],
    fscale: i64,
}

/// The head of `struct statfs` (the 64-bit-inode layout, the only one on
/// arm64); `rest` is room for the fields not read.
#[repr(C)]
struct StatFs {
    f_bsize: u32,
    f_iosize: i32,
    f_blocks: u64,
    f_bfree: u64,
    f_bavail: u64,
    rest: [u8; 4096],
}

unsafe extern "C" {
    fn sysconf(name: i32) -> i64;
    #[cfg_attr(target_arch = "x86_64", link_name = "statfs$INODE64")]
    fn statfs(path: *const c_char, buf: *mut StatFs) -> i32;
    fn sysctlbyname(
        name: *const c_char,
        oldp: *mut c_void,
        oldlenp: *mut usize,
        newp: *mut c_void,
        newlen: usize,
    ) -> i32;
    fn sysctl(
        name: *mut i32,
        namelen: u32,
        oldp: *mut c_void,
        oldlenp: *mut usize,
        newp: *mut c_void,
        newlen: usize,
    ) -> i32;
    fn getrusage(who: i32, usage: *mut Rusage) -> i32;
    fn mach_host_self() -> u32;
    static mach_task_self_: u32;
    fn host_processor_info(
        host: u32,
        flavor: i32,
        out_processor_count: *mut u32,
        out_processor_info: *mut *mut i32,
        out_processor_info_cnt: *mut u32,
    ) -> i32;
    fn host_statistics64(host: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    fn task_info(task: u32, flavor: u32, info: *mut i32, count: *mut u32) -> i32;
    fn vm_deallocate(target_task: u32, address: usize, size: usize) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_queue_beyond_the_processors_is_a_share_of_time() {
        // fscale 2048: load 4.0 on 8 processors fits; 12.0 on 8 waits.
        assert_eq!(run_queue_waiting(4 * 2048, 2048, 8), Some(false));
        assert_eq!(run_queue_waiting(8 * 2048, 2048, 8), Some(false));
        assert_eq!(run_queue_waiting(12 * 2048, 2048, 8), Some(true));
        assert_eq!(run_queue_waiting(12 * 2048, 0, 8), None);
        assert_eq!(run_queue_waiting(12 * 2048, 2048, 0), None);
        // A saturated Mac reads as a saturated Linux or Windows machine, an
        // idle one zero — the figures of the Windows queue's share.
        let share = |load: u32| {
            let mut q = QueueShare::default();
            let mut last = 0;
            for _ in 0..QueueShare::WINDOW {
                last = q.push(run_queue_waiting(load * 2048, 2048, 8).unwrap());
            }
            last
        };
        assert_eq!(share(12), 1_000_000);
        assert_eq!(share(0), 0);
    }

    #[test]
    fn cpu_load_rows_sum_busy_and_kernel() {
        // Two CPUs: user, system, idle, nice.
        let rows = [10, 3, 100, 1, 20, 5, 200, 2];
        assert_eq!(
            sum_cpu_load_rows(&rows, 2),
            Some(CpuTicks {
                busy: 10 + 3 + 1 + 20 + 5 + 2,
                kernel: 8
            })
        );
        assert_eq!(sum_cpu_load_rows(&rows, 3), None);
        assert_eq!(sum_cpu_load_rows(&rows, 0), None);
    }

    fn ifinfo2(ifi_type: u8, flags: u32, ibytes: u64, obytes: u64) -> Vec<u8> {
        let mut m = vec![0u8; 32 + 152];
        let len = m.len() as u16;
        m[0..2].copy_from_slice(&len.to_ne_bytes());
        m[2] = 7;
        m[3] = RTM_IFINFO2;
        m[8..12].copy_from_slice(&flags.to_ne_bytes());
        m[32] = ifi_type;
        m[96..104].copy_from_slice(&ibytes.to_ne_bytes());
        m[104..112].copy_from_slice(&obytes.to_ne_bytes());
        m
    }

    #[test]
    fn iflist2_sums_every_interface_but_loopback() {
        let mut buf = ifinfo2(IFT_LOOP, IFF_LOOPBACK, 999, 999);
        buf.extend(ifinfo2(0x06, 0, 2048, 4096));
        // An address message between the interfaces is skipped.
        buf.extend([8u8, 0, 7, 0x0c, 0, 0, 0, 0]);
        buf.extend(ifinfo2(0x06, 0, 1, 2));
        assert_eq!(parse_iflist2(&buf), Some((2049, 4098)));
        assert_eq!(parse_iflist2(&[]), None);
        // A truncated message ends the walk.
        assert_eq!(parse_iflist2(&buf[..10]), None);
    }

    #[test]
    fn the_sandbox_path_produces_the_ios_list() {
        let mut p = OsProbe::with_reach("/", Reach::Sandbox);
        let mut s = Sample::default();
        p.sample(&mut s);
        assert_eq!(s.names(), super::super::APPLE_IOS_SERIES);
    }
}
