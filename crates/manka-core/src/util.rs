use std::fs;
use std::io;
use std::path::Path;

/// Spawn a console helper (PowerShell, `netstat`, `schtasks`, `tasklist`,
/// `taskkill`, …) without a console window. Manka itself is a GUI process, so
/// a plain child console program would flash a black CMD window, steal focus
/// and reset the Windows idle timer — the popups users see during normal work.
pub fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Async counterpart of [`hidden_command`].
pub fn hidden_tokio_command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.as_std_mut().creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Can the app create files in `dir`? Release builds keep all data inside the
/// install folder (Program Files), which needs administrator rights — the
/// shell uses this check to relaunch through UAC instead of silently failing
/// to save settings and install components.
pub fn dir_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".manka-write-probe");
    match fs::write(&probe, b"1") {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Atomically write a file: write to a sibling temp file, then replace the
/// destination in one system call. On Windows this uses
/// `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`, so a
/// crash mid-write can never leave a half-written or missing settings file.
#[cfg(windows)]
pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    fs::write(&tmp, data)?;
    let from: Vec<u16> = tmp
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let to: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let ok = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        let err = io::Error::last_os_error();
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Atomically write a file: write to a sibling temp file, then rename.
#[cfg(not(windows))]
pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

/// SHA256 of a file as lowercase hex. Used to verify downloaded components
/// against the digests published by GitHub and to detect tampering later.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Verify a downloaded file against an expected SHA256 (hex, case-insensitive,
/// an optional `sha256:` prefix as returned by the GitHub API is accepted).
pub fn verify_sha256(path: &Path, expected: &str) -> Result<(), String> {
    let expected = expected.trim().trim_start_matches("sha256:").to_lowercase();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("Некорректный SHA256 в источнике: {expected}"));
    }
    let actual = sha256_file(path).map_err(|e| format!("Не удалось прочитать файл: {e}"))?;
    if actual != expected {
        let _ = fs::remove_file(path);
        return Err(format!(
            "Контрольная сумма не совпала: ожидалась {expected}, получена {actual}. Файл удалён."
        ));
    }
    Ok(())
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let text = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    if fs::read(path).ok().as_deref() == Some(text.as_slice()) {
        return Ok(());
    }
    atomic_write(path, &text)
}

/// Keep only the last `n` newline-separated lines of a file.
pub fn tail_lines(path: &Path, n: usize) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};

    let n = n.max(1);
    let Ok(mut file) = fs::File::open(path) else {
        return Vec::new();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    // Engine logs contain very long command lines; reading the tail window is
    // enough for the UI and keeps the IPC payload small even on 4 MB logs.
    const MAX_BYTES: u64 = 512 * 1024;
    let start = len.saturating_sub(MAX_BYTES);
    if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut text: &str = &text;
    if start > 0 {
        if let Some(pos) = text.find('\n') {
            text = &text[pos + 1..];
        }
    }
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.len().saturating_sub(n);
    lines[from..].iter().map(|s| s.to_string()).collect()
}

/// Truncate a log file if it grew beyond `limit` bytes.
pub fn trim_log(path: &Path, limit: u64) {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > limit {
            let _ = fs::write(path, b"");
        }
    }
}

/// Preserve a full log that grew beyond `limit` as `<name>.old` instead of
/// erasing the evidence. Called periodically, not for every appended line.
pub fn rotate_log(path: &Path, limit: u64) {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > limit {
            let mut old = path.as_os_str().to_os_string();
            old.push(".old");
            let old = std::path::PathBuf::from(old);
            let _ = fs::remove_file(&old);
            let _ = fs::rename(path, &old);
        }
    }
}

pub fn append_log(path: &Path, line: &str) {
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, Ordering};
    static WRITES: AtomicU32 = AtomicU32::new(0);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if WRITES.fetch_add(1, Ordering::Relaxed).is_multiple_of(64) {
        rotate_log(path, 4 * 1024 * 1024);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(f, "{ts} {line}");
    }
}

/// Native process enumeration/termination via Toolhelp32. The previous
/// implementation spawned hidden PowerShell (`Get-CimInstance ... |
/// Stop-Process`) on every start — a textbook malware pattern that
/// behavioural antivirus engines (Kaspersky) flag on sight. Doing the same
/// through the Win32 API keeps the functionality and drops the pattern.
#[cfg(windows)]
mod proc32 {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };

    pub struct Entry {
        pub pid: u32,
        pub name: String,
        /// Full image path; empty when the process is not accessible (e.g. an
        /// elevated process queried from a non-elevated Manka).
        pub path: String,
    }

    fn image_path(pid: u32) -> String {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return String::new();
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            if ok == 0 {
                String::new()
            } else {
                String::from_utf16_lossy(&buf[..len as usize])
            }
        }
    }

    pub fn list() -> Vec<Entry> {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return Vec::new();
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut out = Vec::new();
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    let pid = entry.th32ProcessID;
                    out.push(Entry {
                        pid,
                        name,
                        path: image_path(pid),
                    });
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            out
        }
    }

    pub fn terminate(pid: u32) -> bool {
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if handle.is_null() {
                return false;
            }
            let ok = TerminateProcess(handle, 1);
            CloseHandle(handle);
            ok != 0
        }
    }
}

/// Kill Manka's own component processes of the given image names, even when
/// they are not tracked by the current app instance (a crash left them behind,
/// or an earlier non-elevated start could not clean them up). Two live
/// `winws` instances both attach WinDivert and make the network unusable, so
/// this runs before every engine/proxy start. Only processes whose image path
/// is inside the Manka components directory are touched.
#[cfg(windows)]
pub fn kill_orphan_components(components: &Path, names: &[&str]) -> usize {
    if names.is_empty() {
        return 0;
    }
    let root = components.to_string_lossy().to_lowercase();
    let mut killed = 0usize;
    for p in proc32::list() {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&p.name)) {
            continue;
        }
        // no path → not provably ours → never touch it
        if p.path.is_empty() || !p.path.to_lowercase().starts_with(&root) {
            continue;
        }
        if proc32::terminate(p.pid) {
            killed += 1;
        }
    }
    killed
}

#[cfg(not(windows))]
pub fn kill_orphan_components(_components: &Path, _names: &[&str]) -> usize {
    0
}

/// Kill leftover winws/winws2/ciadpi (never the proxy).
pub fn kill_orphan_engines(components: &Path) -> usize {
    kill_orphan_components(components, &["winws.exe", "winws2.exe", "ciadpi.exe"])
}

/// Kill leftover Telegram proxies (never the engine).
pub fn kill_orphan_proxies(components: &Path) -> usize {
    kill_orphan_components(components, &["tg-ws-proxy.exe", "TgWsProxy.exe"])
}

/// Kill leftover engine/proxy processes started by a previous Manka run
/// (e.g. after a crash) so the new instance owns them. Processes outside the
/// Manka components directory (CDPI, zapretgui) are never touched.
pub fn kill_stale_components(components: &Path) -> usize {
    kill_orphan_components(
        components,
        &["winws.exe", "winws2.exe", "ciadpi.exe", "tg-ws-proxy.exe"],
    )
}

/// Terminate a process by pid. Used by the wizard's conflict scan after the
/// caller has validated that the target is a known conflicting tool.
#[cfg(windows)]
pub fn terminate_pid(pid: u32) -> bool {
    proc32::terminate(pid)
}

#[cfg(not(windows))]
pub fn terminate_pid(_pid: u32) -> bool {
    false
}

/// (pid, name, exe path) of running processes whose image name is in `names`.
/// Used by the Doctor to find conflicting DPI tools.
#[cfg(windows)]
/// Every process visible to the current user. Used by the traffic monitor.
#[cfg(windows)]
pub fn list_processes() -> Vec<(u32, String, String)> {
    proc32::list()
        .into_iter()
        .map(|p| (p.pid, p.name, p.path))
        .collect()
}

#[cfg(not(windows))]
pub fn list_processes() -> Vec<(u32, String, String)> {
    Vec::new()
}

pub fn find_processes(names: &[&str]) -> Vec<(u32, String, String)> {
    if names.is_empty() {
        return Vec::new();
    }
    proc32::list()
        .into_iter()
        .filter(|p| names.iter().any(|n| n.eq_ignore_ascii_case(&p.name)))
        .map(|p| (p.pid, p.name, p.path))
        .collect()
}

#[cfg(not(windows))]
pub fn find_processes(_names: &[&str]) -> Vec<(u32, String, String)> {
    Vec::new()
}

/// Native Win32 helpers: services (SCM), TCP table (iphlpapi) and the HKCU
/// registry. Everything the app needs periodically happens in-process —
/// no console helper processes at all (AGENTS.md §6), and no hidden-PowerShell
/// patterns for the antivirus to flag.
#[cfg(windows)]
mod win32 {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetIfEntry2, GetIpForwardTable, MIB_IF_ROW2, MIB_IPFORWARDTABLE,
        MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_LISTEN, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegEnumKeyExW,
        RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, KEY_WRITE, REG_DWORD, REG_EXPAND_SZ,
        REG_MULTI_SZ, REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, ControlService, DeleteService, OpenSCManagerW, OpenServiceW,
        QueryServiceStatusEx, SC_MANAGER_ENUMERATE_SERVICE, SC_STATUS_PROCESS_INFO,
        SERVICE_ALL_ACCESS, SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS, SERVICE_STATUS,
        SERVICE_STATUS_PROCESS,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    // ---------------------------------------------------------------- services

    pub fn service_state(name: &str) -> Option<String> {
        unsafe {
            let scm = OpenSCManagerW(
                std::ptr::null(),
                std::ptr::null(),
                SC_MANAGER_ENUMERATE_SERVICE,
            );
            if scm.is_null() {
                return None;
            }
            let svc = OpenServiceW(scm, wide(name).as_ptr(), SERVICE_QUERY_STATUS);
            if svc.is_null() {
                CloseServiceHandle(scm);
                return None;
            }
            let mut status: SERVICE_STATUS_PROCESS = std::mem::zeroed();
            let mut needed = 0u32;
            let ok = QueryServiceStatusEx(
                svc,
                SC_STATUS_PROCESS_INFO,
                &mut status as *mut _ as *mut u8,
                std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
                &mut needed,
            );
            CloseServiceHandle(svc);
            CloseServiceHandle(scm);
            if ok == 0 {
                return None;
            }
            let text = match status.dwCurrentState {
                1 => "STOPPED",
                2 => "START_PENDING",
                3 => "STOP_PENDING",
                4 => "RUNNING",
                7 => "PAUSED",
                _ => "UNKNOWN",
            };
            Some(text.to_string())
        }
    }

    /// Stop a service (best effort). `winws` recreates WinDivert on demand,
    /// so stopping never breaks anything permanently.
    pub fn service_stop(name: &str) {
        unsafe {
            let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SERVICE_ALL_ACCESS);
            if scm.is_null() {
                return;
            }
            let svc = OpenServiceW(scm, wide(name).as_ptr(), SERVICE_ALL_ACCESS);
            if !svc.is_null() {
                let mut status: SERVICE_STATUS = std::mem::zeroed();
                let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut status);
                CloseServiceHandle(svc);
            }
            CloseServiceHandle(scm);
        }
    }

    /// Stop and delete a service (used by the full uninstall for WinDivert).
    pub fn service_stop_delete(name: &str) {
        unsafe {
            let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SERVICE_ALL_ACCESS);
            if scm.is_null() {
                return;
            }
            let svc = OpenServiceW(scm, wide(name).as_ptr(), SERVICE_ALL_ACCESS);
            if !svc.is_null() {
                let mut status: SERVICE_STATUS = std::mem::zeroed();
                let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut status);
                let _ = DeleteService(svc);
                CloseServiceHandle(svc);
            }
            CloseServiceHandle(scm);
        }
    }

    // ---------------------------------------------------------------- TCP table

    /// pid of the process listening on a TCP port (GetExtendedTcpTable).
    pub fn tcp_listener_owner(port: u16) -> Option<u32> {
        const AF_INET: u32 = 2;
        unsafe {
            let mut size = 0u32;
            let _ = GetExtendedTcpTable(
                std::ptr::null_mut(),
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            );
            if size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            let rc = GetExtendedTcpTable(
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            );
            if rc != 0 {
                return None;
            }
            let table = &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
            let rows =
                std::slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize);
            for row in rows {
                // dwLocalPort is a network-byte-order value in the low word
                let p = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
                if p == port && row.dwState == MIB_TCP_STATE_LISTEN as u32 {
                    return Some(row.dwOwningPid);
                }
            }
            None
        }
    }

    /// Default route as (adapter alias, gateway IPv4, MAC) — the network
    /// identity used by per-network strategy memory. Replaces the PowerShell
    /// `Get-NetRoute`/`Get-NetAdapter` call that ran on every network check.
    pub fn default_route() -> Option<(String, String, String, windows_sys::core::GUID)> {
        unsafe {
            let mut size = 0u32;
            let _ = GetIpForwardTable(std::ptr::null_mut(), &mut size, 0);
            if size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            if GetIpForwardTable(buf.as_mut_ptr() as *mut MIB_IPFORWARDTABLE, &mut size, 0) != 0 {
                return None;
            }
            let table = &*(buf.as_ptr() as *const MIB_IPFORWARDTABLE);
            let rows =
                std::slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize);
            let mut best: Option<
                &windows_sys::Win32::NetworkManagement::IpHelper::MIB_IPFORWARDROW,
            > = None;
            for row in rows {
                if row.dwForwardDest != 0 || row.dwForwardMask != 0 || row.dwForwardNextHop == 0 {
                    continue;
                }
                if best
                    .map(|b| row.dwForwardMetric1 < b.dwForwardMetric1)
                    .unwrap_or(true)
                {
                    best = Some(row);
                }
            }
            let row = best?;
            // dwForwardNextHop is network byte order: low byte = first octet
            let nh = row.dwForwardNextHop;
            let gateway = format!(
                "{}.{}.{}.{}",
                nh & 0xFF,
                (nh >> 8) & 0xFF,
                (nh >> 16) & 0xFF,
                (nh >> 24) & 0xFF
            );
            let mut ifrow: MIB_IF_ROW2 = std::mem::zeroed();
            ifrow.InterfaceIndex = row.dwForwardIfIndex;
            if GetIfEntry2(&mut ifrow) != 0 {
                return None;
            }
            let alias_len = ifrow
                .Alias
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(ifrow.Alias.len());
            let alias = String::from_utf16_lossy(&ifrow.Alias[..alias_len]);
            let mac_len = (ifrow.PhysicalAddressLength as usize).min(8);
            let mac = ifrow.PhysicalAddress[..mac_len]
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join("-");
            Some((alias, gateway, mac, ifrow.InterfaceGuid))
        }
    }

    // ---------------------------------------------------------------- registry (HKCU)

    fn reg_get_root(root: HKEY, subkey: &str, value: &str) -> Option<String> {
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, KEY_READ, &mut key) != 0 {
                return None;
            }
            let name = wide(value);
            let mut ty = 0u32;
            let mut size = 0u32;
            let rc = RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                std::ptr::null_mut(),
                &mut size,
            );
            if rc != 0 || ty != REG_SZ || size == 0 {
                RegCloseKey(key);
                return None;
            }
            let mut buf = vec![0u16; (size as usize).div_ceil(2)];
            let rc = RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                buf.as_mut_ptr() as *mut u8,
                &mut size,
            );
            RegCloseKey(key);
            if rc != 0 {
                return None;
            }
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(String::from_utf16_lossy(&buf[..len]))
        }
    }

    pub fn reg_get(subkey: &str, value: &str) -> Option<String> {
        reg_get_root(HKEY_CURRENT_USER, subkey, value)
    }

    pub fn reg_get_hklm(subkey: &str, value: &str) -> Option<String> {
        reg_get_root(HKEY_LOCAL_MACHINE, subkey, value)
    }

    fn reg_get_any_sz_root(root: HKEY, subkey: &str, value: &str) -> Option<String> {
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, KEY_READ, &mut key) != 0 {
                return None;
            }
            let name = wide(value);
            let mut ty = 0u32;
            let mut size = 0u32;
            let rc = RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                std::ptr::null_mut(),
                &mut size,
            );
            if rc != 0 || (ty != REG_SZ && ty != REG_EXPAND_SZ) || size == 0 {
                RegCloseKey(key);
                return None;
            }
            let mut buf = vec![0u16; (size as usize).div_ceil(2)];
            let rc = RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                buf.as_mut_ptr() as *mut u8,
                &mut size,
            );
            RegCloseKey(key);
            if rc != 0 {
                return None;
            }
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(String::from_utf16_lossy(&buf[..len]))
        }
    }

    pub fn reg_get_any_sz_hkcu(subkey: &str, value: &str) -> Option<String> {
        reg_get_any_sz_root(HKEY_CURRENT_USER, subkey, value)
    }

    pub fn reg_get_any_sz_hklm(subkey: &str, value: &str) -> Option<String> {
        reg_get_any_sz_root(HKEY_LOCAL_MACHINE, subkey, value)
    }

    pub fn reg_get_multi_sz_hklm(subkey: &str, value: &str) -> Option<Vec<String>> {
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                wide(subkey).as_ptr(),
                0,
                KEY_READ,
                &mut key,
            ) != 0
            {
                return None;
            }
            let name = wide(value);
            let mut ty = 0u32;
            let mut size = 0u32;
            let rc = RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                std::ptr::null_mut(),
                &mut size,
            );
            if rc != 0 || (ty != REG_MULTI_SZ && ty != REG_SZ) || size == 0 {
                RegCloseKey(key);
                return None;
            }
            let mut buf = vec![0u16; (size as usize).div_ceil(2)];
            let rc = RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                buf.as_mut_ptr() as *mut u8,
                &mut size,
            );
            RegCloseKey(key);
            if rc != 0 {
                return None;
            }
            if ty == REG_SZ {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                let s = String::from_utf16_lossy(&buf[..len]);
                return Some(if s.is_empty() { Vec::new() } else { vec![s] });
            }
            let mut out = Vec::new();
            for chunk in buf.split(|&c| c == 0) {
                if chunk.is_empty() {
                    break;
                }
                out.push(String::from_utf16_lossy(chunk));
            }
            Some(out)
        }
    }

    fn reg_enum_subkeys_root(root: HKEY, subkey: &str) -> Vec<String> {
        let mut out = Vec::new();
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, KEY_READ, &mut key) != 0 {
                return out;
            }
            let mut idx = 0u32;
            loop {
                let mut name = [0u16; 260];
                let mut name_len = name.len() as u32;
                let rc = RegEnumKeyExW(
                    key,
                    idx,
                    name.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if rc != 0 {
                    break;
                }
                out.push(String::from_utf16_lossy(&name[..name_len as usize]));
                idx += 1;
            }
            RegCloseKey(key);
        }
        out
    }

    pub fn reg_enum_subkeys_hkcu(subkey: &str) -> Vec<String> {
        reg_enum_subkeys_root(HKEY_CURRENT_USER, subkey)
    }

    pub fn reg_enum_subkeys_hklm(subkey: &str) -> Vec<String> {
        reg_enum_subkeys_root(HKEY_LOCAL_MACHINE, subkey)
    }

    pub fn reg_create_key_hklm(subkey: &str) -> Result<(), String> {
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            let rc = RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                wide(subkey).as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                std::ptr::null(),
                &mut key,
                std::ptr::null_mut(),
            );
            if rc != 0 {
                return Err(format!("RegCreateKeyExW({subkey}): ошибка {rc}"));
            }
            RegCloseKey(key);
            Ok(())
        }
    }

    pub fn reg_set_hklm_sz(subkey: &str, value: &str, data: &str) -> Result<(), String> {
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            let rc = RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                wide(subkey).as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut key,
                std::ptr::null_mut(),
            );
            if rc != 0 {
                return Err(format!("RegCreateKeyExW({subkey}): ошибка {rc}"));
            }
            let w = wide(data);
            let rc = RegSetValueExW(
                key,
                wide(value).as_ptr(),
                0,
                REG_SZ,
                w.as_ptr() as *const u8,
                (w.len() * 2) as u32,
            );
            RegCloseKey(key);
            if rc != 0 {
                return Err(format!("RegSetValueExW({value}): ошибка {rc}"));
            }
            Ok(())
        }
    }

    pub fn reg_set_hklm_multi_sz(
        subkey: &str,
        value: &str,
        values: &[String],
    ) -> Result<(), String> {
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            let rc = RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                wide(subkey).as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut key,
                std::ptr::null_mut(),
            );
            if rc != 0 {
                return Err(format!("RegCreateKeyExW({subkey}): ошибка {rc}"));
            }
            let mut buf: Vec<u16> = Vec::new();
            for item in values {
                buf.extend(item.encode_utf16());
                buf.push(0);
            }
            buf.push(0);
            if values.is_empty() {
                buf.push(0);
            }
            let rc = RegSetValueExW(
                key,
                wide(value).as_ptr(),
                0,
                REG_MULTI_SZ,
                buf.as_ptr() as *const u8,
                (buf.len() * 2) as u32,
            );
            RegCloseKey(key);
            if rc != 0 {
                return Err(format!("RegSetValueExW({value}): ошибка {rc}"));
            }
            Ok(())
        }
    }

    pub fn reg_delete_tree_hklm(subkey: &str) -> Result<(), String> {
        unsafe {
            let rc = RegDeleteTreeW(HKEY_LOCAL_MACHINE, wide(subkey).as_ptr());
            // ERROR_FILE_NOT_FOUND (2) means already absent.
            if rc != 0 && rc != 2 {
                return Err(format!("RegDeleteTreeW({subkey}): ошибка {rc}"));
            }
            Ok(())
        }
    }

    /// Flush the Windows DNS resolver cache in-process via `dnsapi.dll` without
    /// spawning `ipconfig.exe /flushdns`.
    pub fn flush_dns_resolver_cache() -> bool {
        use windows_sys::Win32::Foundation::FreeLibrary;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        unsafe {
            let dll = LoadLibraryW(wide("dnsapi.dll").as_ptr());
            if dll.is_null() {
                return false;
            }
            let sym = GetProcAddress(dll, c"DnsFlushResolverCache".as_ptr().cast::<u8>());
            let ok = match sym {
                Some(addr) => {
                    let func = std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn() -> i32,
                    >(addr);
                    func() != 0
                }
                None => false,
            };
            FreeLibrary(dll);
            ok
        }
    }

    pub fn reg_set_sz(subkey: &str, value: &str, data: &str) -> Result<(), String> {
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            let rc = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide(subkey).as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut key,
            );
            if rc != 0 {
                return Err(format!("RegOpenKeyExW({subkey}): ошибка {rc}"));
            }
            let w = wide(data);
            let rc = RegSetValueExW(
                key,
                wide(value).as_ptr(),
                0,
                REG_SZ,
                w.as_ptr() as *const u8,
                (w.len() * 2) as u32,
            );
            RegCloseKey(key);
            if rc != 0 {
                return Err(format!("RegSetValueExW({value}): ошибка {rc}"));
            }
            Ok(())
        }
    }

    fn reg_delete_root(root: HKEY, subkey: &str, value: &str) {
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, KEY_SET_VALUE, &mut key) != 0 {
                return;
            }
            let _ = RegDeleteValueW(key, wide(value).as_ptr());
            RegCloseKey(key);
        }
    }

    pub fn reg_delete(subkey: &str, value: &str) {
        reg_delete_root(HKEY_CURRENT_USER, subkey, value);
    }

    pub fn reg_delete_hklm(subkey: &str, value: &str) {
        reg_delete_root(HKEY_LOCAL_MACHINE, subkey, value);
    }

    /// Read a DWORD value. IE settings (`ProxyEnable`) are DWORDs, and
    /// `reg_get` deliberately only returns REG_SZ.
    fn reg_get_dword_root(root: HKEY, subkey: &str, value: &str) -> Option<u32> {
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, KEY_READ, &mut key) != 0 {
                return None;
            }
            let name = wide(value);
            let mut ty = 0u32;
            let mut data = 0u32;
            let mut size = std::mem::size_of::<u32>() as u32;
            let rc = RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                &mut data as *mut u32 as *mut u8,
                &mut size,
            );
            RegCloseKey(key);
            if rc != 0 || ty != REG_DWORD {
                return None;
            }
            Some(data)
        }
    }

    pub fn reg_get_dword(subkey: &str, value: &str) -> Option<u32> {
        reg_get_dword_root(HKEY_CURRENT_USER, subkey, value)
    }

    pub fn reg_get_dword_hklm(subkey: &str, value: &str) -> Option<u32> {
        reg_get_dword_root(HKEY_LOCAL_MACHINE, subkey, value)
    }

    fn reg_set_dword_root(root: HKEY, subkey: &str, value: &str, data: u32) -> Result<(), String> {
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            let rc = RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, KEY_SET_VALUE, &mut key);
            if rc != 0 {
                return Err(format!("RegOpenKeyExW({subkey}): ошибка {rc}"));
            }
            let rc = RegSetValueExW(
                key,
                wide(value).as_ptr(),
                0,
                REG_DWORD,
                &data as *const u32 as *const u8,
                std::mem::size_of::<u32>() as u32,
            );
            RegCloseKey(key);
            if rc != 0 {
                return Err(format!("RegSetValueExW({value}): ошибка {rc}"));
            }
            Ok(())
        }
    }

    pub fn reg_set_dword(subkey: &str, value: &str, data: u32) -> Result<(), String> {
        reg_set_dword_root(HKEY_CURRENT_USER, subkey, value, data)
    }

    pub fn reg_set_dword_hklm(subkey: &str, value: &str, data: u32) -> Result<(), String> {
        reg_set_dword_root(HKEY_LOCAL_MACHINE, subkey, value, data)
    }

    /// All (name, data) string values of an HKCU key (e.g. the Run key).
    pub fn reg_enum(subkey: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide(subkey).as_ptr(),
                0,
                KEY_READ,
                &mut key,
            ) != 0
            {
                return out;
            }
            let mut idx = 0u32;
            loop {
                let mut name = [0u16; 256];
                let mut name_len = name.len() as u32;
                let mut ty = 0u32;
                let mut data = [0u16; 1024];
                let mut data_len = (data.len() * 2) as u32;
                let rc = RegEnumValueW(
                    key,
                    idx,
                    name.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null(),
                    &mut ty,
                    data.as_mut_ptr() as *mut u8,
                    &mut data_len,
                );
                if rc != 0 {
                    break;
                }
                let name_s = String::from_utf16_lossy(&name[..name_len as usize]);
                let data_s = if ty == REG_SZ {
                    let len = data
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or((data_len as usize) / 2);
                    String::from_utf16_lossy(&data[..len])
                } else {
                    String::new()
                };
                out.push((name_s, data_s));
                idx += 1;
            }
            RegCloseKey(key);
        }
        out
    }
}

/// State of a Windows service, e.g. the WinDivert driver. Native SCM call.
#[cfg(windows)]
pub fn service_state(name: &str) -> Option<String> {
    win32::service_state(name)
}

#[cfg(not(windows))]
pub fn service_state(_name: &str) -> Option<String> {
    None
}

/// Stop and delete a Windows service (full uninstall only).
#[cfg(windows)]
pub fn service_stop_delete(name: &str) {
    win32::service_stop_delete(name)
}

#[cfg(not(windows))]
pub fn service_stop_delete(_name: &str) {}

/// Stop a Windows service (best effort).
#[cfg(windows)]
pub fn service_stop(name: &str) {
    win32::service_stop(name)
}

#[cfg(not(windows))]
pub fn service_stop(_name: &str) {}

/// Stop both known WinDivert driver variants. Called right before replacing
/// component files: a loaded driver keeps its own `.sys` locked (os error 32),
/// and `winws` recreates the service on the next start anyway.
#[cfg(windows)]
pub fn stop_windivert_driver() {
    for svc in ["windivert", "windivert2"] {
        win32::service_stop(svc);
    }
}

#[cfg(not(windows))]
pub fn stop_windivert_driver() {}

/// (pid, process name) of the process listening on `port`, if any.
#[cfg(windows)]
pub fn port_owner(port: u16) -> Option<(u32, String)> {
    let pid = win32::tcp_listener_owner(port)?;
    let name = process_name(pid).unwrap_or_else(|| format!("PID {pid}"));
    Some((pid, name))
}

#[cfg(not(windows))]
pub fn port_owner(_port: u16) -> Option<(u32, String)> {
    None
}

/// Default route as (adapter alias, gateway, MAC) for the network identity.
#[cfg(windows)]
pub fn default_route_info() -> Option<(String, String, String)> {
    win32::default_route().map(|(alias, gateway, mac, _)| (alias, gateway, mac))
}

/// Default adapter name and its registry GUID. DNS settings and the DoH screen
/// operate on this adapter only; other adapters (VPN, virtual switches) keep
/// their resolver untouched.
#[cfg(windows)]
pub fn default_route_guid() -> Option<(String, windows_sys::core::GUID)> {
    win32::default_route().map(|(alias, _, _, guid)| (alias, guid))
}

#[cfg(not(windows))]
pub fn default_route_guid() -> Option<(String, windows_sys::core::GUID)> {
    None
}

#[cfg(not(windows))]
pub fn default_route_info() -> Option<(String, String, String)> {
    None
}

/// Read a string value from HKCU. Native registry call.
#[cfg(windows)]
pub fn reg_get_hkcu(subkey: &str, value: &str) -> Option<String> {
    win32::reg_get(subkey, value)
}

/// Read a string value from HKLM (per-machine DNS and interface settings).
#[cfg(windows)]
pub fn reg_get_hklm(subkey: &str, value: &str) -> Option<String> {
    win32::reg_get_hklm(subkey, value)
}

#[cfg(not(windows))]
pub fn reg_get_hklm(_subkey: &str, _value: &str) -> Option<String> {
    None
}

#[cfg(windows)]
pub fn reg_get_dword_hklm(subkey: &str, value: &str) -> Option<u32> {
    win32::reg_get_dword_hklm(subkey, value)
}

#[cfg(not(windows))]
pub fn reg_get_dword_hklm(_subkey: &str, _value: &str) -> Option<u32> {
    None
}

#[cfg(windows)]
pub fn reg_set_dword_hklm(subkey: &str, value: &str, data: u32) -> Result<(), String> {
    win32::reg_set_dword_hklm(subkey, value, data)
}

#[cfg(not(windows))]
pub fn reg_set_dword_hklm(_subkey: &str, _value: &str, _data: u32) -> Result<(), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
pub fn reg_delete_hklm(subkey: &str, value: &str) {
    win32::reg_delete_hklm(subkey, value);
}

#[cfg(not(windows))]
pub fn reg_delete_hklm(_subkey: &str, _value: &str) {}

#[cfg(not(windows))]
pub fn reg_get_hkcu(_subkey: &str, _value: &str) -> Option<String> {
    None
}

/// Write a string value to HKCU.
#[cfg(windows)]
pub fn reg_set_hkcu_sz(subkey: &str, value: &str, data: &str) -> Result<(), String> {
    win32::reg_set_sz(subkey, value, data)
}

#[cfg(not(windows))]
pub fn reg_set_hkcu_sz(_subkey: &str, _value: &str, _data: &str) -> Result<(), String> {
    Err("только Windows".into())
}

/// Delete a value from HKCU (best effort).
#[cfg(windows)]
pub fn reg_delete_hkcu(subkey: &str, value: &str) {
    win32::reg_delete(subkey, value)
}

#[cfg(not(windows))]
pub fn reg_delete_hkcu(_subkey: &str, _value: &str) {}

/// Read a DWORD value from HKCU (`ProxyEnable` and friends).
#[cfg(windows)]
pub fn reg_get_dword_hkcu(subkey: &str, value: &str) -> Option<u32> {
    win32::reg_get_dword(subkey, value)
}

#[cfg(not(windows))]
pub fn reg_get_dword_hkcu(_subkey: &str, _value: &str) -> Option<u32> {
    None
}

/// Write a DWORD value to HKCU.
#[cfg(windows)]
pub fn reg_set_dword_hkcu(subkey: &str, value: &str, data: u32) -> Result<(), String> {
    win32::reg_set_dword(subkey, value, data)
}

#[cfg(not(windows))]
pub fn reg_set_dword_hkcu(_subkey: &str, _value: &str, _data: u32) -> Result<(), String> {
    Err("только Windows".into())
}

/// Enumerate string values of an HKCU key.
#[cfg(windows)]
pub fn reg_enum_hkcu(subkey: &str) -> Vec<(String, String)> {
    win32::reg_enum(subkey)
}

#[cfg(not(windows))]
pub fn reg_enum_hkcu(_subkey: &str) -> Vec<(String, String)> {
    Vec::new()
}

#[cfg(windows)]
pub fn reg_enum_subkeys_hkcu(subkey: &str) -> Vec<String> {
    win32::reg_enum_subkeys_hkcu(subkey)
}

#[cfg(not(windows))]
pub fn reg_enum_subkeys_hkcu(_subkey: &str) -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
pub fn reg_enum_subkeys_hklm(subkey: &str) -> Vec<String> {
    win32::reg_enum_subkeys_hklm(subkey)
}

#[cfg(not(windows))]
pub fn reg_enum_subkeys_hklm(_subkey: &str) -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
pub fn reg_get_any_sz_hkcu(subkey: &str, value: &str) -> Option<String> {
    win32::reg_get_any_sz_hkcu(subkey, value)
}

#[cfg(not(windows))]
pub fn reg_get_any_sz_hkcu(_subkey: &str, _value: &str) -> Option<String> {
    None
}

#[cfg(windows)]
pub fn reg_get_any_sz_hklm(subkey: &str, value: &str) -> Option<String> {
    win32::reg_get_any_sz_hklm(subkey, value)
}

#[cfg(not(windows))]
pub fn reg_get_any_sz_hklm(_subkey: &str, _value: &str) -> Option<String> {
    None
}

#[cfg(windows)]
pub fn reg_get_multi_sz_hklm(subkey: &str, value: &str) -> Option<Vec<String>> {
    win32::reg_get_multi_sz_hklm(subkey, value)
}

#[cfg(not(windows))]
pub fn reg_get_multi_sz_hklm(_subkey: &str, _value: &str) -> Option<Vec<String>> {
    None
}

#[cfg(windows)]
pub fn reg_create_key_hklm(subkey: &str) -> Result<(), String> {
    win32::reg_create_key_hklm(subkey)
}

#[cfg(not(windows))]
pub fn reg_create_key_hklm(_subkey: &str) -> Result<(), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
pub fn reg_set_hklm_sz(subkey: &str, value: &str, data: &str) -> Result<(), String> {
    win32::reg_set_hklm_sz(subkey, value, data)
}

#[cfg(not(windows))]
pub fn reg_set_hklm_sz(_subkey: &str, _value: &str, _data: &str) -> Result<(), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
pub fn reg_set_hklm_multi_sz(subkey: &str, value: &str, values: &[String]) -> Result<(), String> {
    win32::reg_set_hklm_multi_sz(subkey, value, values)
}

#[cfg(not(windows))]
pub fn reg_set_hklm_multi_sz(
    _subkey: &str,
    _value: &str,
    _values: &[String],
) -> Result<(), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
pub fn reg_delete_tree_hklm(subkey: &str) -> Result<(), String> {
    win32::reg_delete_tree_hklm(subkey)
}

#[cfg(not(windows))]
pub fn reg_delete_tree_hklm(_subkey: &str) -> Result<(), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
pub fn flush_dns_resolver_cache() -> bool {
    win32::flush_dns_resolver_cache()
}

#[cfg(not(windows))]
pub fn flush_dns_resolver_cache() -> bool {
    false
}

#[cfg(windows)]
fn process_name(pid: u32) -> Option<String> {
    proc32::list()
        .into_iter()
        .find(|p| p.pid == pid)
        .map(|p| p.name)
}

/// Kill the listening process if it is a known Telegram-proxy build.
#[cfg(windows)]
pub fn stop_port_owner(port: u16) -> Result<String, String> {
    let (pid, name) = port_owner(port).ok_or_else(|| format!("Порт {port} свободен"))?;
    let lower = name.to_lowercase();
    let known =
        lower.contains("tgws") || lower.contains("tg-ws-proxy") || lower.contains("tgwsproxy");
    if !known {
        return Err(format!(
            "Порт {port} занят программой {name} (PID {pid}). Закройте её вручную или смените порт."
        ));
    }
    if !proc32::terminate(pid) {
        return Err(format!("Не удалось остановить {name} (PID {pid})"));
    }
    std::thread::sleep(std::time::Duration::from_millis(400));
    Ok(name)
}

#[cfg(not(windows))]
pub fn stop_port_owner(_port: u16) -> Result<String, String> {
    Err("только Windows".into())
}

/// Is anything listening on the local port?
pub fn port_busy(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        std::time::Duration::from_millis(250),
    )
    .is_ok()
}

pub fn sanitize_file_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn hash_id(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    hex::encode(&h.finalize()[..8])
}

/// Running elevated? Used by the UI to explain why the engine cannot start.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    true
}

/// Relaunch the current executable with a UAC prompt and optional arguments.
#[cfg(windows)]
pub fn relaunch_elevated_with_args(args: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_w = wide(exe.as_os_str());
    let verb = wide(OsStr::new("runas"));
    let args_w = (!args.is_empty()).then(|| wide(OsStr::new(args)));
    let args_ptr = args_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            exe_w.as_ptr(),
            args_ptr,
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if result > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW failed: {result}"))
    }
}

/// Relaunch the current executable with a UAC prompt.
#[cfg(windows)]
pub fn relaunch_elevated() -> Result<(), String> {
    relaunch_elevated_with_args("")
}

#[cfg(not(windows))]
pub fn relaunch_elevated_with_args(_args: &str) -> Result<(), String> {
    Err("elevation is only needed on Windows".into())
}

#[cfg(not(windows))]
pub fn relaunch_elevated() -> Result<(), String> {
    Err("elevation is only needed on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_creates_and_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nested").join("data.json");
        atomic_write(&file, b"one").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"one");
        // replacing an existing file must not fail and must not lose data
        atomic_write(&file, b"two").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"two");
        // no temp files left behind
        let leftovers: Vec<_> = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left: {leftovers:?}");
    }

    #[test]
    fn verify_sha256_accepts_and_rejects() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("blob.bin");
        fs::write(&file, b"manka").unwrap();
        // a digest that does not match must fail and delete the file
        let wrong = "e5b2d34dc22cc34d9d1b44862b046e6ea6a1af7a48b641f29a3e5769cb0f5f13";
        let actual = sha256_file(&file).unwrap();
        assert_eq!(actual.len(), 64);
        verify_sha256(&file, &actual).unwrap();
        verify_sha256(&file, &format!("sha256:{actual}")).unwrap();
        verify_sha256(&file, &actual.to_uppercase()).unwrap();
        assert!(verify_sha256(&file, wrong).is_err());
        // a failed verification removes the tampered file
        assert!(!file.exists());
        // malformed expectations are rejected without touching the file
        fs::write(&file, b"manka").unwrap();
        assert!(verify_sha256(&file, "zzz").is_err());
        assert!(file.exists());
    }

    #[test]
    fn sanitize_keeps_safe_chars() {
        assert_eq!(sanitize_file_name("a-b_c.d"), "a-b_c.d");
        assert_eq!(sanitize_file_name("../etc/passwd"), ".._etc_passwd");
        assert_eq!(sanitize_file_name("a/b\\c:d"), "a_b_c_d");
    }

    #[test]
    fn tail_lines_reads_last_n() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("log.txt");
        let text: String = (1..=50).map(|i| format!("line{i}\n")).collect();
        fs::write(&file, text).unwrap();
        let tail = tail_lines(&file, 3);
        assert_eq!(tail, vec!["line48", "line49", "line50"]);
        assert!(tail_lines(&dir.path().join("missing.log"), 5).is_empty());
    }
}
