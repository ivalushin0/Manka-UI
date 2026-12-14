//! Lightweight traffic monitor.
//!
//! Overall speeds come from the physical interface counters (accurate for all
//! TCP/UDP traffic). Per-process numbers use `GetProcessIoCounters`, which also
//! counts disk I/O, so the UI labels them as process activity rather than
//! pretending to be pure network traffic. No packet capture or ETW is needed.

use serde::Serialize;
use std::collections::HashMap;
use std::time::Instant;

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct ProcessTraffic {
    pub pid: u32,
    pub name: String,
    pub path: String,
    #[ts(type = "number")]
    pub down_bps: u64,
    #[ts(type = "number")]
    pub up_bps: u64,
    #[ts(type = "number")]
    pub total_down: u64,
    #[ts(type = "number")]
    pub total_up: u64,
}

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct TrafficSnapshot {
    #[ts(type = "number")]
    pub at: i64,
    #[ts(type = "number")]
    pub download_bps: u64,
    #[ts(type = "number")]
    pub upload_bps: u64,
    #[ts(type = "number")]
    pub total_down: u64,
    #[ts(type = "number")]
    pub total_up: u64,
    pub processes: Vec<ProcessTraffic>,
}

#[derive(Default)]
pub struct MonitorState {
    prev: Option<Previous>,
}

struct Previous {
    at: Instant,
    in_octets: u64,
    out_octets: u64,
    processes: HashMap<u32, (u64, u64)>,
}

#[cfg(windows)]
fn interface_totals() -> (u64, u64) {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIfTable2, MIB_IF_TABLE2,
    };
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table) != 0 || table.is_null() {
            return (0, 0);
        }
        let mut down = 0u64;
        let mut up = 0u64;
        let count = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
        for row in rows {
            // Physical Ethernet/Wi-Fi/PPP/WWAN only. Tunnel adapters
            // (WARP, TUN, loopback) would double-count the same bytes.
            // IF_OPER_STATUS_OPERATIONAL == 1 in the Ndis enum.
            let physical = matches!(row.Type, 6 | 23 | 71 | 243);
            if physical && row.OperStatus == 1 {
                down = down.saturating_add(row.InOctets);
                up = up.saturating_add(row.OutOctets);
            }
        }
        FreeMibTable(table as *const _);
        (down, up)
    }
}

#[cfg(not(windows))]
fn interface_totals() -> (u64, u64) {
    (0, 0)
}

#[cfg(windows)]
fn process_totals() -> Vec<(u32, String, String, u64, u64)> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetProcessIoCounters, OpenProcess, IO_COUNTERS, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let mut out = Vec::new();
    for (pid, name, path) in crate::util::list_processes() {
        if pid == 0 || pid == 4 {
            continue;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                continue;
            }
            let mut io = IO_COUNTERS::default();
            let ok = GetProcessIoCounters(handle, &mut io);
            CloseHandle(handle);
            if ok != 0 {
                out.push((pid, name, path, io.ReadTransferCount, io.WriteTransferCount));
            }
        }
    }
    out
}

#[cfg(not(windows))]
fn process_totals() -> Vec<(u32, String, String, u64, u64)> {
    Vec::new()
}

impl MonitorState {
    pub fn snapshot(&mut self) -> TrafficSnapshot {
        let now = Instant::now();
        let (in_octets, out_octets) = interface_totals();
        let procs = process_totals();
        let mut snapshot = TrafficSnapshot {
            at: crate::util::now_ms(),
            total_down: in_octets,
            total_up: out_octets,
            ..Default::default()
        };

        if let Some(prev) = &self.prev {
            let secs = now.duration_since(prev.at).as_secs_f64().max(0.001);
            snapshot.download_bps = (in_octets.saturating_sub(prev.in_octets) as f64 / secs) as u64;
            snapshot.upload_bps = (out_octets.saturating_sub(prev.out_octets) as f64 / secs) as u64;
            for (pid, name, path, read, write) in &procs {
                let Some((prev_read, prev_write)) = prev.processes.get(pid).copied() else {
                    continue;
                };
                let down = (read.saturating_sub(prev_read) as f64 / secs) as u64;
                let up = (write.saturating_sub(prev_write) as f64 / secs) as u64;
                if down == 0 && up == 0 {
                    continue;
                }
                snapshot.processes.push(ProcessTraffic {
                    pid: *pid,
                    name: name.clone(),
                    path: path.clone(),
                    down_bps: down,
                    up_bps: up,
                    total_down: *read,
                    total_up: *write,
                });
            }
            snapshot
                .processes
                .sort_by_key(|p| std::cmp::Reverse(p.down_bps + p.up_bps));
            snapshot.processes.truncate(24);
        }

        self.prev = Some(Previous {
            at: now,
            in_octets,
            out_octets,
            processes: procs
                .into_iter()
                .map(|(pid, _, _, read, write)| (pid, (read, write)))
                .collect(),
        });
        snapshot
    }
}
