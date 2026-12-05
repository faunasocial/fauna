//! The Windows probe (`collective.md` § The measurer and the report, the
//! target table, the Windows row).
//!
//! Every series is read through a documented system call declared here with
//! `extern "system"` — no crate — the way the maintainers' reporter
//! (`bins/fauna-fleet-reporter`, its `guest` role) reads memory and disk. The
//! half that turns a call's raw figures into the component's integer units is
//! pure and compiled on every machine for its tests; the calls themselves are
//! Windows-only. A call the platform refuses leaves its series out — never a
//! zero.

/// `FILETIME` units (100 ns) in a millisecond.
const FILETIME_PER_MS: u64 = 10_000;

/// A `FILETIME` duration in whole milliseconds.
pub fn filetime_ms(t: u64) -> u64 {
    t / FILETIME_PER_MS
}

/// `GetSystemTimes`' three totals (summed over processors, `FILETIME` units)
/// as `(cpu.busy_ms, cpu.kernel_ms)`. Its kernel time includes the idle time,
/// so busy is user plus kernel less idle, and kernel is what is left of the
/// kernel time — interrupt and deferred-call time included, as Linux's kernel
/// figure includes irq and softirq.
pub fn busy_kernel_ms(idle: u64, kernel: u64, user: u64) -> (u64, u64) {
    let kernel_busy = kernel.saturating_sub(idle);
    (
        filetime_ms(user.saturating_add(kernel_busy)),
        filetime_ms(kernel_busy),
    )
}

/// `SYSTEM_POWER_STATUS`'s `BatteryFlag` meaning no system battery.
const NO_SYSTEM_BATTERY: u8 = 128;
/// Its "unknown" for every byte field.
const UNKNOWN: u8 = 255;
/// `BatteryFlag`'s charging bit.
const CHARGING: u8 = 8;

/// `GetSystemPowerStatus`' bytes as `(power.mains, power.battery_ppm)`. A
/// machine with no battery runs on mains, as on Linux; with one, the AC line
/// decides, and an unknown line is mains while the battery charges.
pub fn power_series(ac_line: u8, battery_flag: u8, life_percent: u8) -> (bool, Option<i64>) {
    let battery =
        (battery_flag != NO_SYSTEM_BATTERY && battery_flag != UNKNOWN && life_percent <= 100)
            .then(|| i64::from(life_percent) * 10_000);
    let mains = match (battery, ac_line) {
        (None, _) => true,
        (Some(_), 0) => false,
        (Some(_), 1) => true,
        (Some(_), _) => battery_flag & CHARGING != 0,
    };
    (mains, battery)
}

/// One row of `GetIfTable2`, the part the network series read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IfCounters {
    pub if_type: u32,
    /// `InterfaceAndOperStatusFlags`: bit 0 hardware, bit 1 a filter layer.
    pub flags: u8,
    pub in_octets: u64,
    pub out_octets: u64,
}

const IF_HARDWARE: u8 = 1;
const IF_FILTER: u8 = 2;
/// `IF_TYPE_SOFTWARE_LOOPBACK`.
const IF_TYPE_LOOPBACK: u32 = 24;

/// The bytes received and sent over the wire: summed over the hardware
/// interfaces, never loopback and never a filter layer's view of an
/// interface (Windows lists each adapter again under every filter bound to
/// it, each with the adapter's own counts). `None` with no such interface.
pub fn net_totals(rows: impl IntoIterator<Item = IfCounters>) -> Option<(u64, u64)> {
    let mut rx = 0u64;
    let mut tx = 0u64;
    let mut any = false;
    for r in rows {
        if r.flags & IF_HARDWARE == 0 || r.flags & IF_FILTER != 0 || r.if_type == IF_TYPE_LOOPBACK {
            continue;
        }
        rx = rx.saturating_add(r.in_octets);
        tx = tx.saturating_add(r.out_octets);
        any = true;
    }
    any.then_some((rx, tx))
}

/// `UNICODE_STRING`.
#[repr(C)]
#[allow(dead_code)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: usize,
}

/// `SYSTEM_PROCESS_INFORMATION` as `winternl.h` lays it out; its threads'
/// `SYSTEM_THREAD_INFORMATION` follow it at once.
#[repr(C)]
#[allow(dead_code)]
struct ProcessInfo {
    next_entry_offset: u32,
    number_of_threads: u32,
    reserved1: [u8; 48],
    image_name: UnicodeString,
    base_priority: i32,
    unique_process_id: usize,
    reserved2: usize,
    handle_count: u32,
    session_id: u32,
    reserved3: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    reserved4: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    reserved5: usize,
    quota_paged_pool_usage: usize,
    reserved6: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
    reserved7: [i64; 6],
}

/// `SYSTEM_THREAD_INFORMATION` as `winternl.h` lays it out.
#[repr(C)]
#[allow(dead_code)]
struct ThreadInfo {
    reserved1: [i64; 3],
    reserved2: u32,
    start_address: usize,
    client_id: [usize; 2],
    priority: i32,
    base_priority: i32,
    reserved3: u32,
    thread_state: u32,
    wait_reason: u32,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::size_of::<ProcessInfo>() == 0x100);
    assert!(std::mem::size_of::<ThreadInfo>() == 0x50);
    assert!(std::mem::offset_of!(ThreadInfo, thread_state) == 0x44);
};

/// Where a process snapshot's fields sit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotLayout {
    pub process_size: usize,
    pub thread_size: usize,
    pub state_offset: usize,
}

impl SnapshotLayout {
    /// This build's layout of `SystemProcessInformation`.
    pub const NATIVE: Self = Self {
        process_size: std::mem::size_of::<ProcessInfo>(),
        thread_size: std::mem::size_of::<ThreadInfo>(),
        state_offset: std::mem::offset_of!(ThreadInfo, thread_state),
    };
}

/// The thread states of a thread waiting for a processor: ready, standby
/// (chosen to run next on one) and deferred ready.
const WAITING_STATES: [u32; 3] = [1, 3, 7];

fn u32_at(buf: &[u8], at: usize) -> Option<u32> {
    let b = buf.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The processor queue: how many threads of a `SystemProcessInformation`
/// snapshot wait for a processor. `None` when the snapshot is cut short.
pub fn waiting_threads(buf: &[u8], layout: SnapshotLayout) -> Option<u64> {
    let mut at = 0usize;
    let mut waiting = 0u64;
    loop {
        let next = u32_at(buf, at)? as usize;
        let threads = u32_at(buf, at + 4)? as usize;
        let first = at.checked_add(layout.process_size)?;
        for k in 0..threads {
            let state = u32_at(
                buf,
                first
                    .checked_add(k.checked_mul(layout.thread_size)?)?
                    .checked_add(layout.state_offset)?,
            )?;
            waiting += u64::from(WAITING_STATES.contains(&state));
        }
        if next == 0 {
            return Some(waiting);
        }
        at = at.checked_add(next)?;
    }
}

#[cfg(windows)]
pub use probe::OsProbe;

#[cfg(windows)]
mod probe {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;

    use super::super::super::{Probe, QueueShare, Sample, sat_i64};
    use super::{IfCounters, SnapshotLayout};

    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }

    /// `PROCESS_MEMORY_COUNTERS`.
    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    /// `MIB_IF_ROW2`; only the type, the flags and the two octet counts are
    /// read.
    #[repr(C)]
    #[allow(dead_code)]
    struct IfRow2 {
        interface_luid: u64,
        interface_index: u32,
        interface_guid: [u8; 16],
        alias: [u16; 257],
        description: [u16; 257],
        physical_address_length: u32,
        physical_address: [u8; 32],
        permanent_physical_address: [u8; 32],
        mtu: u32,
        if_type: u32,
        tunnel_type: u32,
        media_type: u32,
        physical_medium_type: u32,
        access_type: u32,
        direction_type: u32,
        flags: u8,
        oper_status: u32,
        admin_status: u32,
        media_connect_state: u32,
        network_guid: [u8; 16],
        connection_type: u32,
        transmit_link_speed: u64,
        receive_link_speed: u64,
        in_octets: u64,
        in_other: [u64; 8],
        out_octets: u64,
        out_other: [u64; 8],
    }

    const _: () = {
        assert!(std::mem::size_of::<IfRow2>() == 1352);
        assert!(std::mem::offset_of!(IfRow2, if_type) == 1128);
        assert!(std::mem::offset_of!(IfRow2, flags) == 1152);
        assert!(std::mem::offset_of!(IfRow2, in_octets) == 1208);
        assert!(std::mem::offset_of!(IfRow2, out_octets) == 1280);
    };

    /// `MIB_IF_TABLE2`: the count, then the rows.
    #[repr(C)]
    struct IfTable2 {
        num_entries: u32,
        table: [IfRow2; 1],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        fn GetActiveProcessorCount(group: u16) -> u32;
        fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            available: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
        fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut u64,
            exit: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
        fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: u32, buf: *mut u8, len: u32, returned: *mut u32) -> i32;
    }

    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn GetIfTable2(table: *mut *mut IfTable2) -> u32;
        fn FreeMibTable(memory: *mut c_void);
    }

    const ALL_PROCESSOR_GROUPS: u16 = 0xffff;
    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
    const STATUS_BUFFER_TOO_SMALL: i32 = 0xC000_0023_u32 as i32;

    /// The Windows probe.
    pub struct OsProbe {
        /// The volume's directory, NUL-terminated.
        disk_dir: Vec<u16>,
        /// The process snapshot's buffer, kept between seconds; `u64`s so it
        /// is aligned as the call wants.
        snapshot: Vec<u64>,
        queue: QueueShare,
    }

    impl OsProbe {
        /// A probe of this machine, measuring the volume holding `disk_path`.
        pub fn new(disk_path: impl Into<PathBuf>) -> Self {
            let disk_dir = disk_path
                .into()
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect();
            Self {
                disk_dir,
                snapshot: Vec::new(),
                queue: QueueShare::default(),
            }
        }

        fn processor_queue(&mut self) -> Option<u64> {
            for _ in 0..4 {
                let len = u32::try_from(self.snapshot.len() * 8).unwrap_or(u32::MAX);
                let mut returned = 0u32;
                // SAFETY: the call writes at most `len` bytes into the buffer,
                // which is 8-byte aligned.
                let status = unsafe {
                    NtQuerySystemInformation(
                        SYSTEM_PROCESS_INFORMATION,
                        self.snapshot.as_mut_ptr().cast(),
                        len,
                        &mut returned,
                    )
                };
                match status {
                    0 => {
                        let got = (returned as usize).min(self.snapshot.len() * 8);
                        // SAFETY: the buffer holds `snapshot.len() * 8`
                        // initialised bytes and `got` is no more than that.
                        let bytes = unsafe {
                            std::slice::from_raw_parts(self.snapshot.as_ptr().cast::<u8>(), got)
                        };
                        return super::waiting_threads(bytes, SnapshotLayout::NATIVE);
                    }
                    STATUS_INFO_LENGTH_MISMATCH | STATUS_BUFFER_TOO_SMALL => {
                        // Room for what it asked plus an eighth: threads come
                        // and go between the two calls.
                        let want = (returned as usize).max(64 * 1024);
                        let words = (want + want / 8).div_ceil(8);
                        self.snapshot.resize(words.max(self.snapshot.len() * 2), 0);
                    }
                    _ => return None,
                }
            }
            None
        }

        fn interface_bytes(&self) -> Option<(u64, u64)> {
            let mut table: *mut IfTable2 = std::ptr::null_mut();
            // SAFETY: the call allocates the table and stores its address.
            if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
                return None;
            }
            // SAFETY: a successful call returns `num_entries` rows laid out
            // after the count, valid until `FreeMibTable`.
            let totals = unsafe {
                let n = (*table).num_entries as usize;
                let rows = std::slice::from_raw_parts(
                    std::ptr::addr_of!((*table).table).cast::<IfRow2>(),
                    n,
                );
                super::net_totals(rows.iter().map(|r| IfCounters {
                    if_type: r.if_type,
                    flags: r.flags,
                    in_octets: r.in_octets,
                    out_octets: r.out_octets,
                }))
            };
            // SAFETY: `table` came from `GetIfTable2` and is freed once.
            unsafe { FreeMibTable(table.cast()) };
            totals
        }
    }

    impl Probe for OsProbe {
        fn sample(&mut self, out: &mut Sample) {
            let (mut idle, mut kernel, mut user) = (0u64, 0u64, 0u64);
            // SAFETY: the three outputs are valid u64s (a FILETIME's layout).
            if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0 {
                let (busy, kern) = super::busy_kernel_ms(idle, kernel, user);
                out.set("cpu.busy_ms", sat_i64(busy));
                out.set("cpu.kernel_ms", sat_i64(kern));
            }
            // SAFETY: takes an integer, returns one.
            let online = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
            if online > 0 {
                out.set("cpu.online_m", i64::from(online) * 1_000);
            }
            let mut mem = MemoryStatusEx {
                length: std::mem::size_of::<MemoryStatusEx>() as u32,
                memory_load: 0,
                total_phys: 0,
                avail_phys: 0,
                total_page_file: 0,
                avail_page_file: 0,
                total_virtual: 0,
                avail_virtual: 0,
                avail_extended_virtual: 0,
            };
            // SAFETY: the call fills the struct it is handed, whose length is set.
            if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
                out.set("mem.total_kib", sat_i64(mem.total_phys / 1024));
                out.set("mem.avail_kib", sat_i64(mem.avail_phys / 1024));
            }
            let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
            // SAFETY: `disk_dir` is NUL-terminated; the outputs are valid u64s.
            if unsafe {
                GetDiskFreeSpaceExW(
                    self.disk_dir.as_ptr(),
                    &mut available,
                    &mut total,
                    &mut free,
                )
            } != 0
            {
                out.set("disk.total_kib", sat_i64(total / 1024));
                out.set("disk.free_kib", sat_i64(available / 1024));
            }
            if let Some(q) = self.processor_queue() {
                out.set("load.stalled_ppm", self.queue.push(q > 0));
            }
            if let Some((rx, tx)) = self.interface_bytes() {
                out.set("net.rx_kib", sat_i64(rx / 1024));
                out.set("net.tx_kib", sat_i64(tx / 1024));
            }
            // SAFETY: a pseudo-handle to this process, never closed.
            let me = unsafe { GetCurrentProcess() };
            let (mut created, mut exited, mut kern, mut usr) = (0u64, 0u64, 0u64, 0u64);
            // SAFETY: the four outputs are valid u64s.
            if unsafe { GetProcessTimes(me, &mut created, &mut exited, &mut kern, &mut usr) } != 0 {
                out.set(
                    "self.cpu_ms",
                    sat_i64(super::filetime_ms(kern.saturating_add(usr))),
                );
            }
            let cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
            let mut pmc = ProcessMemoryCounters {
                cb,
                ..Default::default()
            };
            // SAFETY: the call fills the struct it is handed, of the size given.
            if unsafe { K32GetProcessMemoryInfo(me, &mut pmc, cb) } != 0 {
                out.set("self.mem_kib", sat_i64(pmc.working_set_size as u64 / 1024));
            }
            let mut ps = SystemPowerStatus::default();
            // SAFETY: the call fills the struct it is handed.
            if unsafe { GetSystemPowerStatus(&mut ps) } != 0 {
                let (mains, battery) = super::power_series(
                    ps.ac_line_status,
                    ps.battery_flag,
                    ps.battery_life_percent,
                );
                if let Some(b) = battery {
                    out.set("power.battery_ppm", b);
                }
                out.set("power.mains", i64::from(mains));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_times_give_busy_and_kernel_ms() {
        // 4 s idle inside 6 s of kernel time, 3 s of user time.
        assert_eq!(
            busy_kernel_ms(40_000_000, 60_000_000, 30_000_000),
            (5_000, 2_000)
        );
        assert_eq!(busy_kernel_ms(10, 5, 0), (0, 0));
    }

    #[test]
    fn power_follows_the_battery_and_the_line() {
        // A desktop or a VM: no battery, mains whatever the line says.
        assert_eq!(power_series(1, 128, 255), (true, None));
        assert_eq!(power_series(255, 128, 255), (true, None));
        assert_eq!(power_series(255, 255, 255), (true, None));
        // A laptop on its battery, then plugged in.
        assert_eq!(power_series(0, 0, 57), (false, Some(570_000)));
        assert_eq!(power_series(1, 8, 57), (true, Some(570_000)));
        // The line unknown: the charging bit decides.
        assert_eq!(power_series(255, 1 | 8, 3), (true, Some(30_000)));
        assert_eq!(power_series(255, 1, 3), (false, Some(30_000)));
    }

    #[test]
    fn the_wire_is_the_hardware_interfaces_only() {
        let row = |if_type, flags, i, o| IfCounters {
            if_type,
            flags,
            in_octets: i,
            out_octets: o,
        };
        let rows = [
            row(6, IF_HARDWARE, 2048, 4096),
            // The same adapter seen through two filter layers.
            row(6, IF_HARDWARE | IF_FILTER, 2048, 4096),
            row(6, IF_FILTER, 2048, 4096),
            row(IF_TYPE_LOOPBACK, IF_HARDWARE, 999, 999),
            // A tunnel: its bytes cross the wire inside the adapter's.
            row(131, 0, 100, 100),
            row(71, IF_HARDWARE, 1, 2),
        ];
        assert_eq!(net_totals(rows), Some((2049, 4098)));
        assert_eq!(net_totals([row(131, 0, 1, 1)]), None);
    }

    /// A snapshot laid out as `layout`: per process, its threads' states.
    fn snapshot(layout: SnapshotLayout, processes: &[&[u32]]) -> Vec<u8> {
        let mut buf = Vec::new();
        for (i, states) in processes.iter().enumerate() {
            let start = buf.len();
            let size = layout.process_size + states.len() * layout.thread_size;
            buf.resize(start + size, 0xEE);
            let next = if i + 1 == processes.len() { 0 } else { size };
            buf[start..start + 4].copy_from_slice(&(next as u32).to_le_bytes());
            buf[start + 4..start + 8].copy_from_slice(&(states.len() as u32).to_le_bytes());
            for (k, s) in states.iter().enumerate() {
                let at = start + layout.process_size + k * layout.thread_size + layout.state_offset;
                buf[at..at + 4].copy_from_slice(&s.to_le_bytes());
            }
        }
        buf
    }

    #[test]
    fn the_processor_queue_counts_threads_waiting_for_a_processor() {
        for layout in [
            SnapshotLayout::NATIVE,
            SnapshotLayout {
                process_size: 0xB8,
                thread_size: 0x40,
                state_offset: 0x34,
            },
        ] {
            // The idle process's threads run; ready (1), standby (3) and
            // deferred ready (7) wait; waiting on an object (5) does not.
            let buf = snapshot(layout, &[&[2, 2], &[5, 1, 5], &[], &[3, 7, 2, 5]]);
            assert_eq!(waiting_threads(&buf, layout), Some(3));
            // Cut inside the last thread's record: its state is missing.
            let cut = buf.len() - layout.thread_size + layout.state_offset + 3;
            assert_eq!(waiting_threads(&buf[..cut], layout), None);
            assert_eq!(waiting_threads(&[], layout), None);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_volume_the_platform_refuses_leaves_the_disk_series_out() {
        use crate::measure::{Probe, Sample};
        let mut p = OsProbe::new(std::env::temp_dir().join("collective-row-7675-absent"));
        let mut s = Sample::default();
        p.sample(&mut s);
        assert_eq!(s.get("disk.total_kib"), None);
        assert_eq!(s.get("disk.free_kib"), None);
        assert!(s.get("cpu.busy_ms").is_some());
        assert!(s.get("self.cpu_ms").is_some());
    }
}
