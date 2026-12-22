//! Client for the optional `MankaHubd` Windows service.
//!
//! The GUI first tries the service; if the pipe is absent (older install or
//! service disabled) it falls back to the direct child-process path. A service
//! that is installed and running but does not answer is authoritative: the
//! caller gets an error and must not spawn a second winws by hand, otherwise
//! two engines would attach WinDivert to the same traffic.

use std::time::Duration;

use manka_core::model::{Engine, ProcessStatus};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub const SERVICE_NAME: &str = "MankaHubd";
pub const PIPE_NAME: &str = r"\\.\pipe\manka-hubd";

/// How long to wait for a service that is installed but not serving yet.
const STARTUP_WAIT: Duration = Duration::from_secs(6);
/// A stop/start command waits for the child to die; it needs more than status.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
/// Component downloads and preset imports can take minutes on a slow link.
const LONG_RESPONSE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ServiceState {
    /// Not installed (or not visible): use the direct child-process path.
    Missing,
    /// Installed and stopped; only an elevated process may start it.
    Stopped,
    /// Starting or stopping; the pipe will appear shortly.
    Transitional,
    Running,
}

#[cfg(not(windows))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ServiceState {
    Missing,
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// True when the registered service points at *this* executable.
///
/// A portable copy or a second install on the same machine would otherwise
/// talk to the installed service and command an engine that reads a different
/// `data` directory. In that case the client falls back to direct launch.
#[cfg(windows)]
unsafe fn service_binary_matches(service: *mut core::ffi::c_void) -> bool {
    use windows_sys::Win32::System::Services::{QueryServiceConfigW, QUERY_SERVICE_CONFIGW};

    let mut needed = 0u32;
    QueryServiceConfigW(service, std::ptr::null_mut(), 0, &mut needed);
    if needed == 0 {
        return false;
    }
    // QUERY_SERVICE_CONFIGW needs pointer alignment; a byte Vec would be UB.
    let mut buffer = vec![0usize; (needed as usize).div_ceil(std::mem::size_of::<usize>())];
    let config = buffer.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW;
    if QueryServiceConfigW(service, config, needed, &mut needed) == 0 {
        return false;
    }
    let binary = (*config).lpBinaryPathName;
    if binary.is_null() {
        return false;
    }
    let mut len = 0usize;
    while *binary.add(len) != 0 {
        len += 1;
    }
    let raw = String::from_utf16_lossy(std::slice::from_raw_parts(binary, len));
    let path = if let Some(rest) = raw.strip_prefix('"') {
        rest.split('"').next().unwrap_or_default()
    } else {
        raw.split_whitespace().next().unwrap_or_default()
    };
    let Ok(current) = std::env::current_exe() else {
        return false;
    };
    if current.to_string_lossy().eq_ignore_ascii_case(path) {
        return true;
    }
    // Accept the dedicated `manka-hubd.exe` service binary installed in the
    // exact same directory as `manka.exe`.
    if let Some(dir) = current.parent() {
        let sibling = dir.join("manka-hubd.exe");
        if sibling.to_string_lossy().eq_ignore_ascii_case(path) {
            return true;
        }
    }
    false
}

/// Ask the SCM whether the service exists and, when elevated, start it.
///
/// A non-elevated process opening the service with `SERVICE_START` would get
/// ACCESS_DENIED and wrongly conclude the service is absent, so the rights are
/// requested in two steps: query first, ask for START only when we are going to
/// use it (and we are elevated).
#[cfg(windows)]
fn service_state() -> ServiceState {
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatus, StartServiceW,
        SC_MANAGER_CONNECT, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
        SERVICE_START, SERVICE_START_PENDING, SERVICE_STOPPED, SERVICE_STOP_PENDING,
    };

    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return ServiceState::Missing;
        }
        let name = wide(SERVICE_NAME);
        let service = OpenServiceW(
            scm,
            name.as_ptr(),
            SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG,
        );
        if service.is_null() {
            CloseServiceHandle(scm);
            return ServiceState::Missing;
        }
        if !service_binary_matches(service) {
            CloseServiceHandle(service);
            CloseServiceHandle(scm);
            return ServiceState::Missing;
        }
        let mut status = windows_sys::Win32::System::Services::SERVICE_STATUS::default();
        let queried = QueryServiceStatus(service, &mut status) != 0;
        if !queried {
            CloseServiceHandle(service);
            CloseServiceHandle(scm);
            return ServiceState::Missing;
        }
        let state = match status.dwCurrentState {
            SERVICE_RUNNING => ServiceState::Running,
            SERVICE_START_PENDING | SERVICE_STOP_PENDING => ServiceState::Transitional,
            SERVICE_STOPPED => ServiceState::Stopped,
            _ => ServiceState::Transitional,
        };
        let mut state = state;
        if state == ServiceState::Stopped && manka_core::util::is_elevated() {
            CloseServiceHandle(service);
            let service = OpenServiceW(scm, name.as_ptr(), SERVICE_QUERY_STATUS | SERVICE_START);
            if !service.is_null() {
                if StartServiceW(service, 0, std::ptr::null()) != 0 {
                    state = ServiceState::Transitional;
                }
                CloseServiceHandle(service);
            }
        }
        CloseServiceHandle(scm);
        state
    }
}

#[cfg(not(windows))]
fn service_state() -> ServiceState {
    ServiceState::Missing
}

/// Send one line-delimited JSON request and read one reply.
pub async fn call(command: &str) -> Option<Result<Value, String>> {
    call_with(command, None, RESPONSE_TIMEOUT).await
}

async fn call_with(
    command: &str,
    extra: Option<Value>,
    response_timeout: Duration,
) -> Option<Result<Value, String>> {
    use tokio::net::windows::named_pipe::ClientOptions;

    let state = service_state();
    if state == ServiceState::Missing {
        return None;
    }
    let wait_until = if state == ServiceState::Running {
        // A running service creates its pipe at startup; a short retry covers
        // the moment between SCM reporting RUNNING and the first instance.
        tokio::time::Instant::now() + Duration::from_secs(2)
    } else {
        tokio::time::Instant::now() + STARTUP_WAIT
    };
    let client = loop {
        match ClientOptions::new().open(PIPE_NAME) {
            Ok(client) => break client,
            Err(e) => {
                if tokio::time::Instant::now() >= wait_until {
                    let hint = if state == ServiceState::Stopped {
                        "Служба MankaHubd остановлена. Запустите её от имени администратора \
                         (services.msc → MankaHubd → Запустить)."
                    } else {
                        "Служба MankaHubd не отвечает. Перезапустите службу MankaHubd."
                    };
                    return Some(Err(format!("{hint} ({e})")));
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        }
    };

    let mut request = json!({ "cmd": command });
    if let Some(object) = request.as_object_mut() {
        object.insert("pid".into(), json!(std::process::id()));
        if let Some(Value::Object(extra)) = extra {
            for (k, v) in extra {
                object.insert(k, v);
            }
        }
    }
    let mut body = serde_json::to_vec(&request).ok()?;
    body.push(b'\n');

    let mut client = client;
    let written = tokio::time::timeout(Duration::from_secs(5), client.write_all(&body)).await;
    match written {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Some(Err(format!("hubd write: {e}"))),
        Err(_) => return Some(Err("hubd write timeout".into())),
    }

    let mut reader = BufReader::new(client);
    let mut line = String::new();
    let read = tokio::time::timeout(response_timeout, reader.read_line(&mut line)).await;
    match read {
        Ok(Ok(n)) if n > 0 => match serde_json::from_str::<Value>(&line) {
            Ok(value) => Some(Ok(value)),
            Err(e) => Some(Err(format!("hubd response: {e}"))),
        },
        Ok(Ok(_)) => Some(Err("hubd closed the pipe without a response".into())),
        Ok(Err(e)) => Some(Err(format!("hubd read: {e}"))),
        Err(_) => Some(Err("hubd timeout".into())),
    }
}

async fn status_command(command: &str) -> Option<Result<ProcessStatus, String>> {
    let value = call(command).await?;
    Some(value.and_then(status_from))
}

fn status_from(value: Value) -> Result<ProcessStatus, String> {
    if value["ok"].as_bool() != Some(true) {
        return Err(value["error"]
            .as_str()
            .unwrap_or("hubd command failed")
            .to_string());
    }
    serde_json::from_value(value["status"].clone()).map_err(|e| format!("hubd status: {e}"))
}

pub async fn engine_up() -> Option<Result<ProcessStatus, String>> {
    status_command("start_engine").await
}

pub async fn start_candidate(
    engine: Engine,
    strategy_id: &str,
    template: &str,
) -> Option<Result<ProcessStatus, String>> {
    let value = call_with(
        "start_candidate",
        Some(json!({
            "engine": engine.id(),
            "strategy_id": strategy_id,
            "template": template,
        })),
        RESPONSE_TIMEOUT,
    )
    .await?;
    Some(value.and_then(status_from))
}

pub async fn engine_down() -> Option<Result<ProcessStatus, String>> {
    status_command("stop_engine").await
}

pub async fn proxy_up() -> Option<Result<ProcessStatus, String>> {
    status_command("start_proxy").await
}

pub async fn proxy_down() -> Option<Result<ProcessStatus, String>> {
    status_command("stop_proxy").await
}

/// `None` means the service is not installed: the caller keeps using the
/// direct child-process path (0.7.x behaviour and portable installs).
pub async fn stop_all() -> Option<Result<(), String>> {
    let value = call("stop_all").await?;
    Some(match value {
        Ok(v) if v["ok"].as_bool() == Some(true) => Ok(()),
        Ok(v) => Err(v["error"].as_str().unwrap_or("hubd stop_all failed").into()),
        Err(e) => Err(e),
    })
}

pub async fn status() -> Option<Result<(ProcessStatus, ProcessStatus), String>> {
    let value = call("status").await?;
    Some(value.and_then(|value| {
        if value["ok"].as_bool() != Some(true) {
            return Err(value["error"]
                .as_str()
                .unwrap_or("hubd status failed")
                .to_string());
        }
        let engine = serde_json::from_value(value["engine"].clone())
            .map_err(|e| format!("hubd engine status: {e}"))?;
        let proxy = serde_json::from_value(value["proxy"].clone())
            .map_err(|e| format!("hubd proxy status: {e}"))?;
        Ok((engine, proxy))
    }))
}

/// True when the service is installed and answered a `ping`. Used to keep
/// "kill orphans" from killing the service-owned engine.
pub async fn is_active() -> bool {
    matches!(call("ping").await, Some(Ok(_)))
}

/// Install/update a component through MankaHubd. `None` means the service is
/// absent (portable/old install) and the caller must use UAC fallback.
pub async fn install_component(
    id: &str,
    force: bool,
) -> Option<Result<manka_core::model::ComponentStatus, String>> {
    let value = call_with(
        "install_component",
        Some(json!({ "id": id, "force": force })),
        LONG_RESPONSE_TIMEOUT,
    )
    .await?;
    Some(value.and_then(|v| {
        if v["ok"].as_bool() != Some(true) {
            return Err(v["error"]
                .as_str()
                .unwrap_or("hubd install_component failed")
                .to_string());
        }
        serde_json::from_value(v["component"].clone()).map_err(|e| format!("hubd component: {e}"))
    }))
}

pub async fn rollback_component(
    id: &str,
) -> Option<Result<manka_core::model::ComponentStatus, String>> {
    let value = call_with(
        "rollback_component",
        Some(json!({ "id": id })),
        RESPONSE_TIMEOUT,
    )
    .await?;
    Some(value.and_then(|v| {
        if v["ok"].as_bool() != Some(true) {
            return Err(v["error"]
                .as_str()
                .unwrap_or("hubd rollback_component failed")
                .to_string());
        }
        serde_json::from_value(v["component"].clone()).map_err(|e| format!("hubd component: {e}"))
    }))
}

pub async fn zapretgui_import() -> Option<Result<manka_core::zapretgui::ZapretguiReport, String>> {
    let value = call_with("zapretgui_import", None, LONG_RESPONSE_TIMEOUT).await?;
    Some(value.and_then(|v| {
        if v["ok"].as_bool() != Some(true) {
            return Err(v["error"]
                .as_str()
                .unwrap_or("hubd zapretgui_import failed")
                .to_string());
        }
        serde_json::from_value(v["report"].clone())
            .map_err(|e| format!("hubd zapretgui report: {e}"))
    }))
}

/// Ask MankaHubd to undo adapter DNS / IPv6 changes left by old Manka builds.
/// Returns `None` when the service is absent (caller falls back to direct
/// elevated execution or waits for the next start).
pub async fn restore_legacy_dns() -> Option<Result<(), String>> {
    let value = call("restore_legacy_dns").await?;
    Some(match value {
        Ok(v) if v["ok"].as_bool() == Some(true) => Ok(()),
        Ok(v) => Err(v["error"]
            .as_str()
            .unwrap_or("hubd legacy DNS restore failed")
            .into()),
        Err(e) => Err(e),
    })
}

fn ai_status_from(value: Value) -> Result<manka_core::ai::AiRuntimeStatus, String> {
    if value["ok"].as_bool() != Some(true) {
        return Err(value["error"]
            .as_str()
            .unwrap_or("hubd AI command failed")
            .to_string());
    }
    serde_json::from_value(value["status"].clone()).map_err(|e| format!("hubd AI status: {e}"))
}

/// None means MankaHubd is not installed/running; AI Smart DNS requires the service.
pub async fn ai_status() -> Option<Result<manka_core::ai::AiRuntimeStatus, String>> {
    let value = call("ai_status").await?;
    Some(value.and_then(ai_status_from))
}

pub async fn ai_apply() -> Option<Result<manka_core::ai::AiRuntimeStatus, String>> {
    let value = call("ai_apply").await?;
    Some(value.and_then(ai_status_from))
}

/// Reset the service's stop hold and reconcile Meta Horizon DNS immediately.
/// `None` means MankaHubd is absent; Meta DNS, like Smart DNS, is daemon-owned.
pub async fn meta_dns_apply() -> Option<Result<(), String>> {
    let value = call("meta_dns_apply").await?;
    Some(match value {
        Ok(v) if v["ok"].as_bool() == Some(true) => Ok(()),
        Ok(v) => Err(v["error"]
            .as_str()
            .unwrap_or("hubd Meta DNS apply failed")
            .into()),
        Err(e) => Err(e),
    })
}
