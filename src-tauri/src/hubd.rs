//! Headless Windows service (`manka.exe --hubd`).
//!
//! The regular GUI runs as the logged-in user. This mode is started by the
//! Service Control Manager as `LocalSystem` and owns winws/winws2 and the
//! Telegram proxy. The GUI talks to it over a local named pipe and keeps the
//! old direct child-process path as a fallback when the service is absent.
//!
//! The service never writes `settings.json`: the GUI remains the only writer
//! of user intent, and the service only follows start/stop commands. Otherwise
//! a service restart could resurrect an engine the user switched off.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;

use manka_core::dns_server::{self, ResolverConfig, ResolverStatus};
use manka_core::paths::Paths;
use manka_core::runner::ProcessManager;
use manka_core::settings::Settings;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::ai_host::AiHost;
use crate::engine;
use crate::meta_dns::MetaDnsHost;
use crate::state::CoreState;

pub const SERVICE_NAME: &str = "MankaHubd";
pub const PIPE_NAME: &str = r"\\.\pipe\manka-hubd";

static SERVICE_STATUS_HANDLE: AtomicUsize = AtomicUsize::new(0);
static STOP: AtomicBool = AtomicBool::new(false);

/// Service runtime state. `engine_hold` / `proxy_hold` are set by an explicit
/// stop command so the supervisor does not immediately undo a user "off" or a
/// temporary stop made for a component reinstall.
struct Hub {
    core: CoreState,
    engine_hold: AtomicBool,
    proxy_hold: AtomicBool,
    dns_task: tokio::sync::Mutex<Option<(watch::Sender<()>, tokio::task::JoinHandle<()>)>>,
    dns_key: tokio::sync::Mutex<String>,
    dns_status: Arc<Mutex<ResolverStatus>>,
    /// AI Smart DNS (separate loopback Aidns + Manka-owned NRPT rules).
    ai: Arc<AiHost>,
    ai_check_running: Arc<AtomicBool>,
    /// Meta Horizon clean DNS on a second loopback dnsproxy + its own NRPT rule.
    meta_dns: Arc<MetaDnsHost>,
}

impl Hub {
    fn new() -> Self {
        let paths = Paths::detect();
        let _ = paths.ensure();
        let settings = Settings::load_read_only(&paths);
        Self {
            core: CoreState {
                paths,
                settings: Mutex::new(settings),
                processes: ProcessManager::default(),
                cancel: AtomicBool::new(false),
                auto_lock: tokio::sync::Mutex::new(()),
                engine_lock: tokio::sync::Mutex::new(()),
                network_changed: tokio::sync::Notify::new(),
                list_check_cancel: AtomicBool::new(false),
                list_check_lock: tokio::sync::Mutex::new(()),
                monitor: Mutex::new(manka_core::monitor::MonitorState::default()),
                tray: Mutex::new(None),
                last_engine_error: Mutex::new(None),
            },
            engine_hold: AtomicBool::new(false),
            proxy_hold: AtomicBool::new(false),
            dns_task: tokio::sync::Mutex::new(None),
            dns_key: tokio::sync::Mutex::new(String::new()),
            dns_status: Arc::new(Mutex::new(ResolverStatus::default())),
            ai: Arc::new(AiHost::new()),
            ai_check_running: Arc::new(AtomicBool::new(false)),
            meta_dns: Arc::new(MetaDnsHost::new()),
        }
    }

    /// The GUI is the writer; re-read its file before every command so a
    /// strategy or port change applies without restarting the service.
    fn reload_settings(&self) {
        let settings = Settings::load_read_only(&self.core.paths);
        if let Ok(mut slot) = self.core.settings.lock() {
            *slot = settings;
        }
    }

    fn log(&self, line: &str) {
        manka_core::util::append_log(&self.core.paths.logs().join("hubd.log"), line);
    }

    async fn shutdown(&self) {
        // Remove Manka-owned NRPT rules and stop Aidns before the service exits.
        self.ai.hold.store(true, Ordering::SeqCst);
        if let Some(e) = self.ai.stop(&self.core.paths, false, None).await {
            self.log(&format!("ai shutdown cleanup error: {e}"));
        }
        if let Some(e) = self.meta_dns.stop(&self.core.paths).await {
            self.log(&format!("Meta DNS shutdown cleanup error: {e}"));
        }
        if let Some((stop, task)) = self.dns_task.lock().await.take() {
            drop(stop);
            let _ = task.await;
        }
        // Wait for an in-flight start to finish (the handler holds the engine
        // lock), then kill whatever it managed to spawn.
        engine::stop_all_processes(&self.core).await;
        self.log("service stopped, engine and proxy terminated");
    }

    /// Start, restart or stop the local DNS resolver from the current settings.
    async fn sync_dns_resolver(&self) -> ResolverStatus {
        let settings = crate::state::settings_of(&self.core);
        let mut task_slot = self.dns_task.lock().await;
        let mut key_slot = self.dns_key.lock().await;
        if !settings.dns_local_enabled {
            if let Some((stop, task)) = task_slot.take() {
                drop(stop);
                let _ = task.await;
            }
            key_slot.clear();
            return self.reset_dns_status();
        }

        let config = local_resolver_config(&self.core.paths, &settings);
        let key = format!(
            "{:?}|{}|{}|{}|{}",
            config.doh_url,
            config.upstream,
            config.block_aaaa,
            config.hosts_path.display(),
            config.port
        );
        let alive = task_slot
            .as_ref()
            .map(|(_, task)| !task.is_finished())
            .unwrap_or(false);
        if alive && *key_slot == key {
            return self.dns_status_snapshot();
        }
        if let Some((stop, task)) = task_slot.take() {
            drop(stop);
            let _ = task.await;
        }
        *key_slot = key;
        if let Ok(mut status) = self.dns_status.lock() {
            *status = ResolverStatus {
                doh: config.doh_url.is_some(),
                ..Default::default()
            };
        }
        let status = self.dns_status.clone();
        let (stop, stop_rx) = watch::channel(());
        *task_slot = Some((
            stop,
            tokio::spawn(dns_server::serve(config, status, stop_rx)),
        ));
        // Give the localhost bind a moment so callers can refuse to switch the
        // adapter DNS to a resolver that failed to start.
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let snapshot = self.dns_status_snapshot();
            if snapshot.running || snapshot.error.is_some() {
                return snapshot;
            }
        }
        self.dns_status_snapshot()
    }

    fn dns_status_snapshot(&self) -> ResolverStatus {
        self.dns_status
            .lock()
            .map(|status| status.clone())
            .unwrap_or_default()
    }

    fn reset_dns_status(&self) -> ResolverStatus {
        if let Ok(mut status) = self.dns_status.lock() {
            *status = ResolverStatus::default();
        }
        self.dns_status_snapshot()
    }

    fn component_status(&self, id: &str) -> Result<manka_core::model::ComponentStatus, String> {
        manka_core::components::status(&self.core.paths)
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| format!("Компонент {id} не найден"))
    }

    /// Install/update a component as LocalSystem. The GUI stays unprivileged
    /// and only sends the fixed component id + force flag; manifest URLs,
    /// asset patterns and SHA256 verification all stay inside the service.
    async fn install_component(
        &self,
        id: &str,
        force: bool,
    ) -> Result<manka_core::model::ComponentStatus, String> {
        if !matches!(id, "zapret" | "tgws" | "byedpi") {
            return Err(format!("Неизвестный компонент {id}"));
        }
        self.reload_settings();
        let settings = crate::state::settings_of(&self.core);
        let progress = |_p: manka_core::components::Progress| {};
        if id == "tgws" {
            let was_running = crate::engine::proxy_running(&self.core).await;
            let old_hold = self.proxy_hold.swap(true, Ordering::SeqCst);
            if was_running {
                let _ = crate::engine::stop_proxy_process(&self.core).await;
            }
            let _ = manka_core::util::kill_orphan_proxies(&self.core.paths.components());
            let result = async {
                let release = manka_core::components::latest_tgws_release().await?;
                manka_core::components::install_tgws(&self.core.paths, &release, &progress, force)
                    .await
            }
            .await;
            if result.is_ok() && was_running {
                self.proxy_hold.store(false, Ordering::SeqCst);
                let _ = crate::engine::start_proxy_process(&self.core).await;
            } else {
                self.proxy_hold.store(old_hold, Ordering::SeqCst);
            }
            result?;
        } else {
            let was_running = crate::engine::engine_running(&self.core).await;
            let old_hold = self.engine_hold.swap(true, Ordering::SeqCst);
            if was_running {
                let _ = crate::engine::stop_engine_process(&self.core).await;
            }
            let _ = manka_core::util::kill_orphan_engines(&self.core.paths.components());
            if id == "zapret" {
                manka_core::util::stop_windivert_driver();
                tokio::time::sleep(Duration::from_millis(600)).await;
            }
            let result = async {
                if id == "zapret" {
                    let commit = manka_core::components::latest_zapret_commit().await?;
                    manka_core::components::install_zapret(
                        &self.core.paths,
                        &commit,
                        &progress,
                        force,
                    )
                    .await
                } else {
                    let release = manka_core::components::latest_byedpi_release().await?;
                    manka_core::components::install_byedpi(
                        &self.core.paths,
                        &release,
                        &progress,
                        force,
                    )
                    .await
                }
            }
            .await;
            if result.is_ok() && was_running && settings.enabled {
                self.engine_hold.store(false, Ordering::SeqCst);
                let _ = crate::engine::start_engine_process(&self.core).await;
            } else {
                self.engine_hold.store(old_hold, Ordering::SeqCst);
            }
            result?;
        }
        self.log(&format!("component {id} installed (force={force})"));
        self.component_status(id)
    }

    async fn rollback_component(
        &self,
        id: &str,
    ) -> Result<manka_core::model::ComponentStatus, String> {
        if !matches!(id, "zapret" | "tgws" | "byedpi") {
            return Err(format!("Неизвестный компонент {id}"));
        }
        self.reload_settings();
        let settings = crate::state::settings_of(&self.core);
        match id {
            "zapret" => {
                manka_core::components::rollback_zapret(&self.core.paths)?;
                if settings.enabled {
                    let _ = crate::engine::start_engine_process(&self.core).await;
                }
            }
            "byedpi" => {
                manka_core::components::rollback_byedpi(&self.core.paths)?;
                if settings.enabled {
                    let _ = crate::engine::start_engine_process(&self.core).await;
                }
            }
            _ => {
                manka_core::components::rollback_tgws(&self.core.paths)?;
                if settings.tgws_enabled {
                    let _ = crate::engine::start_proxy_process(&self.core).await;
                }
            }
        }
        self.log(&format!("component {id} rolled back"));
        self.component_status(id)
    }
}

fn local_resolver_config(paths: &Paths, settings: &Settings) -> ResolverConfig {
    let provider = settings.dns_local_provider.trim().to_ascii_lowercase();
    let preset = match provider.as_str() {
        "cloudflare" | "google" | "quad9" => Some(provider.as_str()),
        _ => None,
    };
    let mut v4: Vec<String> = Vec::new();
    let mut doh = None;
    if let Some(preset) = preset {
        if let Ok(resolved) = manka_core::dns::resolve_provider(preset, "", "", "") {
            v4 = resolved.v4;
            doh = resolved.doh;
        }
    }
    let custom_doh = settings.dns_local_doh_url.trim();
    if !custom_doh.is_empty() {
        if manka_core::dns::valid_doh_url(custom_doh) {
            doh = Some(custom_doh.to_string());
        } else {
            doh = None;
        }
    }
    let upstream = settings.dns_local_upstream.trim();
    let upstream = if let Ok(addr) = upstream.parse::<std::net::SocketAddr>() {
        addr
    } else if let Ok(ip) = upstream.parse::<std::net::IpAddr>() {
        std::net::SocketAddr::new(ip, 53)
    } else if let Some(ip) = v4.first().and_then(|s| s.parse::<std::net::IpAddr>().ok()) {
        std::net::SocketAddr::new(ip, 53)
    } else {
        std::net::SocketAddr::from(([1, 1, 1, 1], 53))
    };
    ResolverConfig {
        doh_url: doh,
        upstream,
        block_aaaa: settings.dns_local_block_aaaa,
        hosts_path: paths.hosts_file(),
        port: 53,
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Installer guard: the NSIS hooks create `data\hubd.update` before touching
/// manka.exe. A service start during the upgrade must not hold the binary, so
/// it reports STOPPED immediately. A stale marker (crashed installer) expires
/// after 15 minutes instead of disabling the service forever.
fn update_marker() -> Option<std::path::PathBuf> {
    let paths = Paths::detect();
    let marker = paths.root().join("hubd.update");
    if !marker.exists() {
        return None;
    }
    let stale = std::fs::metadata(&marker)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|time| time.elapsed().ok())
        .map(|age| age > Duration::from_secs(15 * 60))
        .unwrap_or(false);
    if stale {
        let _ = std::fs::remove_file(&marker);
        return None;
    }
    Some(marker)
}

#[cfg(windows)]
unsafe fn set_status(state: u32, accepted: u32, checkpoint: u32, wait_hint: u32) {
    use windows_sys::Win32::System::Services::{
        SetServiceStatus, SERVICE_STATUS, SERVICE_WIN32_OWN_PROCESS,
    };
    let handle = SERVICE_STATUS_HANDLE.load(Ordering::SeqCst) as *mut core::ffi::c_void;
    if handle.is_null() {
        return;
    }
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: accepted,
        dwWin32ExitCode: 0,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: checkpoint,
        dwWaitHint: wait_hint,
    };
    SetServiceStatus(handle, &status);
}

#[cfg(windows)]
unsafe extern "system" fn handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut core::ffi::c_void,
    _context: *mut core::ffi::c_void,
) -> u32 {
    use windows_sys::Win32::System::Services::{
        SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE,
        SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_STOP_PENDING,
    };
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            STOP.store(true, Ordering::SeqCst);
            set_status(SERVICE_STOP_PENDING, 0, 1, 10_000);
        }
        SERVICE_CONTROL_INTERROGATE if !STOP.load(Ordering::SeqCst) => {
            set_status(
                SERVICE_RUNNING,
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN,
                0,
                0,
            );
        }
        _ => {}
    }
    0
}

#[cfg(windows)]
unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    use windows_sys::Win32::System::Services::{
        RegisterServiceCtrlHandlerExW, SERVICE_START_PENDING, SERVICE_STOPPED,
    };
    let name = wide(SERVICE_NAME);
    let handle = RegisterServiceCtrlHandlerExW(
        name.as_ptr(),
        Some(handler),
        std::ptr::null::<core::ffi::c_void>(),
    );
    if handle.is_null() {
        return;
    }
    SERVICE_STATUS_HANDLE.store(handle as usize, Ordering::SeqCst);
    set_status(SERVICE_START_PENDING, 0, 1, 15_000);
    if let Some(marker) = update_marker() {
        // The installer is replacing manka.exe. Starting the engine now would
        // lock the binary and make the upgrade fail; a GUI that reconnects may
        // also have just asked the SCM to start us.
        manka_core::util::append_log(
            &Paths::detect().logs().join("hubd.log"),
            &format!(
                "update in progress ({}), refusing to start",
                marker.display()
            ),
        );
        set_status(SERVICE_STOPPED, 0, 0, 0);
        return;
    }

    let result = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime.block_on(async {
            let hub = Arc::new(Hub::new());
            hub.log(&format!(
                "service started, version {}",
                env!("CARGO_PKG_VERSION")
            ));
            let result = run_server(hub.clone(), true).await;
            hub.shutdown().await;
            result
        }),
        Err(e) => Err(format!("tokio runtime: {e}")),
    };
    if let Err(e) = result {
        manka_core::util::append_log(
            &Paths::detect().logs().join("hubd.log"),
            &format!("service stopped with error: {e}"),
        );
    }
    set_status(SERVICE_STOPPED, 0, 0, 0);
}

/// Entry point for `manka.exe --hubd`.
#[cfg(windows)]
pub fn run() -> Result<(), String> {
    use windows_sys::Win32::Foundation::ERROR_FAILED_SERVICE_CONTROLLER_CONNECT;
    use windows_sys::Win32::System::Services::{StartServiceCtrlDispatcherW, SERVICE_TABLE_ENTRYW};

    let name = wide(SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_ptr() as *mut u16,
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: std::ptr::null_mut(),
            lpServiceProc: None,
        },
    ];
    let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
    if ok != 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
    if err == ERROR_FAILED_SERVICE_CONTROLLER_CONNECT {
        // Manual run (`manka.exe --hubd` from a console): same pipe and engine
        // code without the SCM, which makes the service testable without an
        // install. Ctrl+C stops the children cleanly.
        return run_manual();
    }
    Err(format!("StartServiceCtrlDispatcher failed: {err}"))
}

#[cfg(not(windows))]
pub fn run() -> Result<(), String> {
    Err("hubd is Windows-only".into())
}

#[cfg(windows)]
fn run_manual() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let hub = Arc::new(Hub::new());
        hub.log(&format!(
            "manual hubd started, version {}",
            env!("CARGO_PKG_VERSION")
        ));
        let server = tokio::spawn(run_server(hub.clone(), false));
        let _ = tokio::signal::ctrl_c().await;
        STOP.store(true, Ordering::SeqCst);
        let result = match server.await {
            Ok(result) => result,
            Err(e) => Err(format!("hubd task: {e}")),
        };
        hub.shutdown().await;
        result
    })
}

#[cfg(windows)]
fn security_attributes() -> Result<
    (
        windows_sys::Win32::Security::SECURITY_ATTRIBUTES,
        *mut core::ffi::c_void,
    ),
    String,
> {
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;

    // SYSTEM and administrators get full control; interactive users (the GUI)
    // get it too, but a network logon token does not have INTERACTIVE, so the
    // pipe cannot be reached over SMB. `P` protects the DACL from inheritance.
    let sddl = wide("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;IU)");
    let mut descriptor: *mut core::ffi::c_void = std::ptr::null_mut();
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(format!(
            "pipe security descriptor: {}",
            std::io::Error::last_os_error()
        ));
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    Ok((attributes, descriptor))
}

#[cfg(windows)]
fn create_pipe(first: bool) -> Result<tokio::net::windows::named_pipe::NamedPipeServer, String> {
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows_sys::Win32::Foundation::LocalFree;

    let mut last_error = String::new();
    // A service restart can overlap the previous instance's pipe teardown;
    // ERROR_PIPE_BUSY on `first_pipe_instance` is transient.
    for attempt in 0..10 {
        let mut options = ServerOptions::new();
        options.first_pipe_instance(first).max_instances(64);
        let (mut attributes, descriptor) = security_attributes()?;
        let result = unsafe {
            options.create_with_security_attributes_raw(
                PIPE_NAME,
                &mut attributes as *mut _ as *mut core::ffi::c_void,
            )
        };
        unsafe {
            LocalFree(descriptor);
        }
        match result {
            Ok(pipe) => return Ok(pipe),
            Err(e) => {
                last_error = format!("create pipe {PIPE_NAME}: {e}");
                if !first || attempt == 9 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
    Err(last_error)
}

/// Accept connections until STOP is set, then terminate the children. The pipe
/// is recreated before the current instance is served, so a GUI status poll
/// never waits for a start/stop command to finish.
async fn run_server(hub: Arc<Hub>, service_mode: bool) -> Result<(), String> {
    let mut server = create_pipe(true)?;
    if service_mode {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Services::{
                SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_RUNNING,
            };
            set_status(
                SERVICE_RUNNING,
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN,
                0,
                0,
            );
        }
    }
    hub.log(&format!("pipe ready ({PIPE_NAME})"));
    let supervisor = tokio::spawn(supervise(hub.clone()));
    let ai_supervisor = tokio::spawn(ai_supervise(hub.clone()));
    let meta_dns_supervisor = tokio::spawn(meta_dns_supervise(hub.clone()));

    let mut result = Ok(());
    loop {
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        tokio::select! {
            connected = server.connect() => {
                if let Err(e) = connected {
                    if STOP.load(Ordering::SeqCst) {
                        break;
                    }
                    result = Err(format!("pipe connect: {e}"));
                    break;
                }
            }
            _ = tokio::time::sleep(Duration::from_secs(1)) => {
                continue;
            }
        }
        let connected = server;
        server = match create_pipe(false) {
            Ok(next) => next,
            Err(e) => {
                result = Err(e);
                break;
            }
        };
        let hub = hub.clone();
        tokio::spawn(async move {
            let _ = serve_client(connected, hub).await;
        });
    }
    STOP.store(true, Ordering::SeqCst);
    supervisor.abort();
    ai_supervisor.abort();
    meta_dns_supervisor.abort();
    result
}

async fn serve_client(
    mut client: tokio::net::windows::named_pipe::NamedPipeServer,
    hub: Arc<Hub>,
) -> Result<(), String> {
    let mut line = String::new();
    {
        let mut reader = BufReader::new(&mut client);
        let read = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line)).await;
        match read {
            Ok(Ok(n)) if n > 0 => {}
            _ => return Ok(()),
        }
    }
    let response = handle_request(&hub, line.trim()).await;
    let mut body = serde_json::to_vec(&response).map_err(|e| e.to_string())?;
    body.push(b'\n');
    tokio::time::timeout(Duration::from_secs(10), client.write_all(&body))
        .await
        .map_err(|_| "pipe write timeout".to_string())?
        .map_err(|e| format!("pipe write: {e}"))?;
    Ok(())
}

async fn handle_request(hub: &Hub, text: &str) -> Value {
    let request: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return json!({"ok": false, "error": format!("bad request: {e}")}),
    };
    let command = request
        .get("cmd")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let from_pid = request.get("pid").and_then(|v| v.as_u64()).unwrap_or(0);
    let status = |s: manka_core::model::ProcessStatus| json!({"ok": true, "status": s});
    match command {
        "ping" => json!({
            "ok": true,
            "service": SERVICE_NAME,
            "version": env!("CARGO_PKG_VERSION"),
            "pid": std::process::id(),
        }),
        "status" => {
            let (engine, proxy) = engine::statuses_local(&hub.core).await;
            json!({"ok": true, "engine": engine, "proxy": proxy})
        }
        "start_engine" => {
            hub.reload_settings();
            // An explicit start is the user's intent: drop the hold before the
            // attempt, so a failed start is still retried by the supervisor.
            hub.engine_hold.store(false, Ordering::SeqCst);
            // Serialise with shutdown: if the service is stopping while this
            // command is in flight, STOP is set under the same lock and no
            // engine is spawned after the final cleanup pass.
            let _guard = hub.core.engine_lock.lock().await;
            if STOP.load(Ordering::SeqCst) {
                return json!({"ok": false, "error": "service is stopping"});
            }
            match engine::start_engine_process_locked(&hub.core).await {
                Ok(s) => status(s),
                Err(e) => {
                    hub.log(&format!("start_engine (pid {from_pid}) failed: {e}"));
                    json!({"ok": false, "error": e})
                }
            }
        }
        "stop_engine" => {
            hub.engine_hold.store(true, Ordering::SeqCst);
            match engine::stop_engine_process(&hub.core).await {
                Ok(s) => status(s),
                Err(e) => {
                    hub.log(&format!("stop_engine (pid {from_pid}) failed: {e}"));
                    json!({"ok": false, "error": e})
                }
            }
        }
        "start_proxy" => {
            hub.reload_settings();
            hub.proxy_hold.store(false, Ordering::SeqCst);
            let _guard = hub.core.engine_lock.lock().await;
            if STOP.load(Ordering::SeqCst) {
                return json!({"ok": false, "error": "service is stopping"});
            }
            match engine::start_proxy_process_locked(&hub.core).await {
                Ok(s) => status(s),
                Err(e) => {
                    hub.log(&format!("start_proxy (pid {from_pid}) failed: {e}"));
                    json!({"ok": false, "error": e})
                }
            }
        }
        "stop_proxy" => {
            hub.proxy_hold.store(true, Ordering::SeqCst);
            match engine::stop_proxy_process(&hub.core).await {
                Ok(s) => status(s),
                Err(e) => {
                    hub.log(&format!("stop_proxy (pid {from_pid}) failed: {e}"));
                    json!({"ok": false, "error": e})
                }
            }
        }
        "stop_all" => {
            hub.engine_hold.store(true, Ordering::SeqCst);
            hub.proxy_hold.store(true, Ordering::SeqCst);
            hub.ai.hold.store(true, Ordering::SeqCst);
            let _ = hub.ai.stop(&hub.core.paths, false, None).await;
            hub.ai_check_running.store(false, Ordering::SeqCst);
            let meta_cleanup = hub.meta_dns.stop(&hub.core.paths).await;
            if let Some(e) = meta_cleanup {
                hub.log(&format!("Meta DNS stop cleanup error: {e}"));
            }
            engine::stop_all_processes(&hub.core).await;
            json!({"ok": true})
        }
        "ai_status" => {
            let status = hub.ai.status().await;
            json!({"ok": true, "status": status})
        }
        "ai_apply" => {
            hub.reload_settings();
            let settings = crate::state::settings_of(&hub.core);
            let status = hub
                .ai
                .apply_from_settings(&hub.core.paths, &settings, false, true)
                .await;
            hub.log(&format!(
                "ai_apply pid={from_pid}: enabled={} running={} nrpt={} error={:?}",
                status.enabled, status.running, status.nrpt_rules, status.error
            ));
            json!({"ok": true, "status": status})
        }
        "ai_stop" => {
            hub.ai.hold.store(true, Ordering::SeqCst);
            let cleanup = hub.ai.stop(&hub.core.paths, false, None).await;
            let status = hub.ai.status().await;
            json!({"ok": cleanup.is_none(), "status": status, "error": cleanup})
        }
        "meta_dns_apply" => {
            hub.reload_settings();
            let settings = crate::state::settings_of(&hub.core);
            hub.meta_dns.apply(&hub.core.paths, &settings).await;
            hub.log(&format!(
                "meta_dns_apply pid={from_pid}: enabled={}",
                settings.meta_horizon_dns
            ));
            json!({"ok": true})
        }
        "dns_local_status" => {
            json!({"ok": true, "status": hub.dns_status_snapshot()})
        }
        "dns_ensure_local" => {
            hub.reload_settings();
            let status = hub.sync_dns_resolver().await;
            if status.running {
                json!({"ok": true, "status": status})
            } else {
                json!({
                    "ok": false,
                    "error": status.error.clone().unwrap_or_else(|| "локальный DNS не запустился".into()),
                    "status": status
                })
            }
        }
        "dns_reload" => {
            hub.reload_settings();
            let status = hub.sync_dns_resolver().await;
            json!({"ok": true, "status": status})
        }
        "install_component" => {
            let id = request
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let force = request
                .get("force")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match hub.install_component(id, force).await {
                Ok(component) => json!({"ok": true, "component": component}),
                Err(e) => {
                    hub.log(&format!("install_component {id} failed: {e}"));
                    json!({"ok": false, "error": e})
                }
            }
        }
        "rollback_component" => {
            let id = request
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            match hub.rollback_component(id).await {
                Ok(component) => json!({"ok": true, "component": component}),
                Err(e) => {
                    hub.log(&format!("rollback_component {id} failed: {e}"));
                    json!({"ok": false, "error": e})
                }
            }
        }
        "zapretgui_import" => {
            hub.reload_settings();
            let progress = |_p: manka_core::components::Progress| {};
            match manka_core::zapretgui::fetch_and_import(&hub.core.paths, &progress).await {
                Ok(report) => json!({"ok": true, "report": report}),
                Err(e) => json!({"ok": false, "error": e}),
            }
        }
        _ => json!({"ok": false, "error": format!("unknown command: {command}")}),
    }
}

fn backoff_sec(failures: u32) -> i64 {
    let exponent = failures.saturating_sub(1).min(5);
    (60i64 * 2i64.pow(exponent)).min(1800)
}

/// The GUI can be closed while the bypass must stay up, so the service keeps
/// the engine and proxy alive itself. The GUI supervisor does the same while it
/// runs; both check the actual child, so they never start a second copy.
async fn supervise(hub: Arc<Hub>) {
    let mut engine_failures = 0u32;
    let mut engine_retry_at = 0i64;
    let mut proxy_failures = 0u32;
    let mut proxy_retry_at = 0i64;
    // Give the network stack a moment at boot; the GUI may connect meanwhile.
    tokio::time::sleep(Duration::from_secs(3)).await;
    loop {
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        hub.reload_settings();
        let settings = crate::state::settings_of(&hub.core);
        let now = manka_core::util::now_ms();
        let _ = hub.sync_dns_resolver().await;

        if settings.enabled
            && !hub.engine_hold.load(Ordering::SeqCst)
            && now >= engine_retry_at
            && !hub.core.processes.engine_running().await
        {
            match engine::start_engine_process(&hub.core).await {
                Ok(_) => {
                    engine_failures = 0;
                    hub.log("supervisor: engine started");
                }
                Err(e) => {
                    engine_failures = engine_failures.saturating_add(1);
                    let backoff = backoff_sec(engine_failures);
                    engine_retry_at = now + backoff * 1000;
                    hub.log(&format!(
                        "supervisor: engine start failed: {e}; retry in {backoff}s"
                    ));
                }
            }
        } else if hub.core.processes.engine_running().await {
            engine_failures = 0;
        }

        if settings.tgws_enabled
            && !hub.proxy_hold.load(Ordering::SeqCst)
            && now >= proxy_retry_at
            && !hub
                .core
                .processes
                .proxy_status(&hub.core.paths.logs().join("tgws.log"))
                .await
                .running
        {
            match engine::start_proxy_process(&hub.core).await {
                Ok(_) => {
                    proxy_failures = 0;
                    hub.log("supervisor: telegram proxy started");
                }
                Err(e) => {
                    proxy_failures = proxy_failures.saturating_add(1);
                    let backoff = backoff_sec(proxy_failures);
                    proxy_retry_at = now + backoff * 1000;
                    hub.log(&format!(
                        "supervisor: proxy start failed: {e}; retry in {backoff}s"
                    ));
                }
            }
        } else if hub
            .core
            .processes
            .proxy_status(&hub.core.paths.logs().join("tgws.log"))
            .await
            .running
        {
            proxy_failures = 0;
        }

        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

/// Meta Horizon clean-DNS lifecycle. Independent from AI Smart DNS so turning
/// off the bypass or AI must not break the native Oculus runtime's resolver.
async fn meta_dns_supervise(hub: Arc<Hub>) {
    let mut last_net = manka_core::network::current_key();
    tokio::time::sleep(Duration::from_secs(2)).await;
    loop {
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        hub.reload_settings();
        let settings = crate::state::settings_of(&hub.core);
        let net = manka_core::network::current_key();
        let changed = !net.is_empty() && !last_net.is_empty() && net != last_net;
        if !net.is_empty() {
            last_net = net;
        }
        hub.meta_dns.tick(&hub.core.paths, &settings, changed).await;
    }
}

/// AI Smart DNS lifecycle + scheduled self-healing. Checks do not block engine
/// supervision; a due check runs in a spawned task and updates Manka's own
/// state file + Manka-owned NRPT rules, leaving ordinary DNS untouched.
async fn ai_supervise(hub: Arc<Hub>) {
    const AUTO_INTERVAL_MS: i64 = 30 * 60 * 1000;
    let mut last_net = manka_core::network::current_key();
    let mut last_auto = manka_core::util::now_ms();
    // Give the network stack and settings file a moment after boot.
    tokio::time::sleep(Duration::from_secs(3)).await;
    loop {
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        let started = tokio::time::Instant::now();
        tokio::time::sleep(Duration::from_secs(4)).await;
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        hub.reload_settings();
        let settings = crate::state::settings_of(&hub.core);
        let now = manka_core::util::now_ms();
        let net = manka_core::network::current_key();
        let mut changed = started.elapsed() > Duration::from_secs(30);
        if !net.is_empty() && !last_net.is_empty() && net != last_net {
            changed = true;
        }
        if !net.is_empty() {
            last_net = net;
        }
        let _ = hub.ai.tick(&hub.core.paths, &settings, changed).await;

        let due = settings.enabled
            && settings.ai_enabled
            && settings.ai_auto_check
            && (now.saturating_sub(last_auto) >= AUTO_INTERVAL_MS
                // After upgrading from a build whose check only probed the
                // landing page, stored choices are discarded on purpose. Run a
                // fresh auth-aware check now instead of waiting 30 minutes.
                || !manka_core::ai::state_is_current(&manka_core::ai::effective_state(
                    &hub.core.paths,
                    &settings,
                )));
        if due && !hub.ai_check_running.swap(true, Ordering::SeqCst) {
            last_auto = now;
            let hub2 = hub.clone();
            tokio::spawn(async move {
                let settings = crate::state::settings_of(&hub2.core);
                let catalog = manka_core::ai::catalog_from_settings(&settings);
                hub2.log("ai_auto_check: started");
                let state = manka_core::ai::check(&settings, &catalog, None).await;
                match manka_core::ai::write_state(&hub2.core.paths, &state) {
                    Ok(()) => {
                        let working = state
                            .services
                            .iter()
                            .filter(|s| {
                                manka_core::ai::chosen_for(
                                    &settings,
                                    &state,
                                    &catalog,
                                    &s.service_id,
                                )
                                .is_some()
                            })
                            .count();
                        hub2.log(&format!(
                            "ai_auto_check: checked {} service(s), working {}",
                            state.services.len(),
                            working
                        ));
                        if working == 0 {
                            hub2.log("ai_auto_check: no working DNS for selected AI services");
                        }
                        // The user may have toggled the mode or selection during
                        // the long probe: only apply a still-enabled fresh snapshot.
                        hub2.reload_settings();
                        let fresh = crate::state::settings_of(&hub2.core);
                        if !STOP.load(Ordering::SeqCst) {
                            let _ = hub2
                                .ai
                                .apply_from_settings(&hub2.core.paths, &fresh, false, false)
                                .await;
                        }
                    }
                    Err(e) => hub2.log(&format!("ai_auto_check: state write failed: {e}")),
                }
                hub2.ai_check_running.store(false, Ordering::SeqCst);
            });
        }
    }
}
