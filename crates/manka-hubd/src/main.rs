#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Standalone headless Windows service (`manka-hubd.exe`).
//!
//! Separated from the Tauri/WebView2 GUI executable (`manka.exe`) so:
//! - `manka.exe` stays a clean unprivileged desktop GUI with zero LocalSystem
//!   service entry points, zero NRPT/registry policy writes, and zero embedded
//!   executables.
//! - `manka-hubd.exe` is a small pure-Rust service owning `winws`/`winws2`/
//!   `ciadpi`, `tg-ws-proxy`, and the shared loopback `dnsproxy` + native Win32
//!   NRPT rules (zero PowerShell spawns).

mod ai_host;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use manka_core::model::{Engine, ProcessStatus, Strategy};
use manka_core::paths::Paths;
use manka_core::runner::ProcessManager;
use manka_core::settings::Settings;
use manka_core::{args, builtin, repository};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::ai_host::DnsHost;

pub const SERVICE_NAME: &str = "MankaHubd";
pub const PIPE_NAME: &str = r"\\.\pipe\manka-hubd";
const MAX_REQUEST_BYTES: usize = 256 * 1024;

static SERVICE_STATUS_HANDLE: AtomicUsize = AtomicUsize::new(0);
static STOP: AtomicBool = AtomicBool::new(false);

struct Hub {
    paths: Paths,
    settings: Mutex<Settings>,
    processes: ProcessManager,
    engine_lock: tokio::sync::Mutex<()>,
    engine_hold: AtomicBool,
    proxy_hold: AtomicBool,
    dns: Arc<DnsHost>,
}

impl Hub {
    fn new() -> Self {
        let paths = Paths::detect();
        let _ = paths.ensure();
        let settings = Settings::load_read_only(&paths);
        Self {
            paths,
            settings: Mutex::new(settings),
            processes: ProcessManager::default(),
            engine_lock: tokio::sync::Mutex::new(()),
            engine_hold: AtomicBool::new(false),
            proxy_hold: AtomicBool::new(false),
            dns: Arc::new(DnsHost::new()),
        }
    }

    fn settings(&self) -> Settings {
        self.settings.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn reload_settings(&self) {
        let settings = Settings::load_read_only(&self.paths);
        if let Ok(mut slot) = self.settings.lock() {
            *slot = settings;
        }
    }

    fn log(&self, line: &str) {
        manka_core::util::append_log(&self.paths.logs().join("hubd.log"), line);
    }

    async fn statuses_local(&self) -> (ProcessStatus, ProcessStatus) {
        let engine = self
            .processes
            .engine_status(&self.paths.logs().join("engine.log"))
            .await;
        let proxy = self
            .processes
            .proxy_status(&self.paths.logs().join("tgws.log"))
            .await;
        (engine, proxy)
    }

    async fn start_engine_process(&self) -> Result<ProcessStatus, String> {
        let _guard = self.engine_lock.lock().await;
        self.start_engine_process_locked().await
    }

    async fn start_engine_process_locked(&self) -> Result<ProcessStatus, String> {
        let settings = self.settings();
        let strategy = repository::active(&self.paths, &settings, settings.engine)
            .ok_or("Нет активной стратегии для этого движка")?;
        self.start_strategy_locked(&settings, &strategy).await
    }

    async fn start_strategy_locked(
        &self,
        settings: &Settings,
        strategy: &Strategy,
    ) -> Result<ProcessStatus, String> {
        let kit = self.paths.strategy_kit_dir(strategy);
        let engine_dir = self.paths.engine_dir();
        let rendered = args::render(
            strategy,
            settings,
            &self.paths,
            engine_dir.as_deref(),
            kit.as_deref(),
        )?;
        let exe = rendered.exe.ok_or_else(|| {
            if strategy.engine == Engine::Byedpi {
                "ByeDPI не установлен. Откройте «Компоненты» и установите ByeDPI.".to_string()
            } else {
                "Zapret не установлен. Откройте «Компоненты» и установите Zapret 2.".to_string()
            }
        })?;
        let log = self.paths.logs().join("engine.log");
        let _ = manka_core::util::kill_orphan_engines(&self.paths.components());
        self.processes
            .start_engine(&exe, &rendered.args, rendered.working_dir.as_deref(), &log)
            .await?;
        tokio::time::sleep(Duration::from_millis(900)).await;
        let status = self.processes.engine_status(&log).await;
        if !status.running {
            let tail = manka_core::util::tail_lines(&log, 10).join(" | ");
            return Err(if tail.is_empty() {
                "Движок завершился сразу после запуска.".into()
            } else {
                format!("Движок завершился: {tail}")
            });
        }
        self.log(&format!("engine started: {}", strategy.name));
        Ok(status)
    }

    async fn stop_engine_process(&self) -> Result<ProcessStatus, String> {
        let _guard = self.engine_lock.lock().await;
        let log = self.paths.logs().join("engine.log");
        self.processes.stop_engine(&log).await;
        let _ = manka_core::util::kill_orphan_engines(&self.paths.components());
        self.log("engine stopped");
        Ok(ProcessStatus::default())
    }

    async fn start_proxy_process(&self) -> Result<ProcessStatus, String> {
        let _guard = self.engine_lock.lock().await;
        self.start_proxy_process_locked().await
    }

    async fn start_proxy_process_locked(&self) -> Result<ProcessStatus, String> {
        let settings = self.settings();
        let exe = self
            .paths
            .tgws_exe()
            .ok_or_else(|| "TG WS Proxy не установлен".to_string())?;
        let log = self.paths.logs().join("tgws.log");
        self.processes.stop_proxy(&log).await;
        let _ = manka_core::util::kill_orphan_proxies(&self.paths.components());
        let mut owner = manka_core::util::port_owner(settings.tgws_port);
        if owner.is_some() {
            tokio::time::sleep(Duration::from_millis(700)).await;
            owner = manka_core::util::port_owner(settings.tgws_port);
        }
        if let Some((pid, name)) = owner {
            return Err(format!(
                "Порт {} занят: {name} (PID {pid}). Остановите его на экране Telegram или смените порт.",
                settings.tgws_port
            ));
        }
        let args = args::tgws_args(&settings);
        self.processes
            .start_proxy(&exe, &args, exe.parent(), &log)
            .await?;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let status = self.processes.proxy_status(&log).await;
        if !status.running {
            let tail = manka_core::util::tail_lines(&log, 10).join(" | ");
            return Err(format!("Прокси завершился: {tail}"));
        }
        self.log("tgws started");
        Ok(status)
    }

    async fn stop_proxy_process(&self) -> Result<ProcessStatus, String> {
        let _guard = self.engine_lock.lock().await;
        let log = self.paths.logs().join("tgws.log");
        self.processes.stop_proxy(&log).await;
        let _ = manka_core::util::kill_orphan_proxies(&self.paths.components());
        self.log("tgws stopped");
        Ok(ProcessStatus::default())
    }

    async fn stop_all_processes(&self) {
        let _guard = self.engine_lock.lock().await;
        let engine_log = self.paths.logs().join("engine.log");
        let proxy_log = self.paths.logs().join("tgws.log");
        self.processes.stop_all(&engine_log, &proxy_log).await;
        let _ = manka_core::util::kill_orphan_engines(&self.paths.components());
        let _ = manka_core::util::kill_orphan_proxies(&self.paths.components());
        self.log("engine and proxy stopped");
    }

    async fn shutdown(&self) {
        self.dns.hold_all();
        if let Some(e) = self.dns.stop_all(&self.paths).await {
            self.log(&format!("DNS shutdown cleanup error: {e}"));
        }
        self.stop_all_processes().await;
        self.log("service stopped, engine and proxy terminated");
    }

    fn component_status(&self, id: &str) -> Result<manka_core::model::ComponentStatus, String> {
        manka_core::components::status(&self.paths)
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| format!("Компонент {id} не найден"))
    }

    /// Resolve a candidate strategy for unprivileged autoselection strictly
    /// against known built-in/installed strategies so arbitrary Lua or paths
    /// can never be injected over the named pipe.
    fn resolve_candidate(
        &self,
        engine: Engine,
        strategy_id: &str,
        template: &str,
    ) -> Option<Strategy> {
        let trimmed = template.trim();
        let all = repository::all(&self.paths);
        if let Some(found) = all
            .into_iter()
            .find(|s| s.engine == engine && s.id == strategy_id && s.template.trim() == trimmed)
        {
            return Some(found);
        }
        builtin::catalog(engine, true)
            .into_iter()
            .find(|s| s.template.trim() == trimmed)
    }

    async fn install_component(
        &self,
        id: &str,
        force: bool,
    ) -> Result<manka_core::model::ComponentStatus, String> {
        if !matches!(id, "zapret" | "tgws" | "byedpi") {
            return Err(format!("Неизвестный компонент {id}"));
        }
        self.reload_settings();
        let settings = self.settings();
        let progress = |_p: manka_core::components::Progress| {};
        if id == "tgws" {
            let was_running = self
                .processes
                .proxy_status(&self.paths.logs().join("tgws.log"))
                .await
                .running;
            let old_hold = self.proxy_hold.swap(true, Ordering::SeqCst);
            if was_running {
                let _ = self.stop_proxy_process().await;
            }
            let _ = manka_core::util::kill_orphan_proxies(&self.paths.components());
            let result = async {
                let release = manka_core::components::latest_tgws_release().await?;
                manka_core::components::install_tgws(&self.paths, &release, &progress, force).await
            }
            .await;
            if result.is_ok() && was_running {
                self.proxy_hold.store(false, Ordering::SeqCst);
                let _ = self.start_proxy_process().await;
            } else {
                self.proxy_hold.store(old_hold, Ordering::SeqCst);
            }
            result?;
        } else {
            let was_running = self.processes.engine_running().await;
            let old_hold = self.engine_hold.swap(true, Ordering::SeqCst);
            if was_running {
                let _ = self.stop_engine_process().await;
            }
            let _ = manka_core::util::kill_orphan_engines(&self.paths.components());
            if id == "zapret" {
                manka_core::util::stop_windivert_driver();
                tokio::time::sleep(Duration::from_millis(600)).await;
            }
            let result = async {
                if id == "zapret" {
                    let commit = manka_core::components::latest_zapret_commit().await?;
                    manka_core::components::install_zapret(&self.paths, &commit, &progress, force)
                        .await
                } else {
                    let release = manka_core::components::latest_byedpi_release().await?;
                    manka_core::components::install_byedpi(&self.paths, &release, &progress, force)
                        .await
                }
            }
            .await;
            if result.is_ok() && was_running && settings.enabled {
                self.engine_hold.store(false, Ordering::SeqCst);
                let _ = self.start_engine_process().await;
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
        let settings = self.settings();
        match id {
            "zapret" => {
                manka_core::components::rollback_zapret(&self.paths)?;
                if settings.enabled {
                    let _ = self.start_engine_process().await;
                }
            }
            "byedpi" => {
                manka_core::components::rollback_byedpi(&self.paths)?;
                if settings.enabled {
                    let _ = self.start_engine_process().await;
                }
            }
            _ => {
                manka_core::components::rollback_tgws(&self.paths)?;
                if settings.tgws_enabled {
                    let _ = self.start_proxy_process().await;
                }
            }
        }
        self.log(&format!("component {id} rolled back"));
        self.component_status(id)
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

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

#[cfg(windows)]
fn run_service() -> Result<(), String> {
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
        return run_manual();
    }
    Err(format!("StartServiceCtrlDispatcher failed: {err}"))
}

#[cfg(not(windows))]
fn run_service() -> Result<(), String> {
    Err("manka-hubd is Windows-only".into())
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

#[cfg(windows)]
async fn run_server(hub: Arc<Hub>, service_mode: bool) -> Result<(), String> {
    let mut server = create_pipe(true)?;
    if service_mode {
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
    let legacy_settings = hub.settings();
    if manka_core::dns::legacy_active(&legacy_settings) {
        match manka_core::dns::restore_legacy(&legacy_settings).await {
            Ok(()) => hub.log("legacy system DNS state restored on service start"),
            Err(e) => hub.log(&format!(
                "legacy system DNS restore on service start failed: {e}"
            )),
        }
    }
    hub.log(&format!("pipe ready ({PIPE_NAME})"));
    let supervisor = tokio::spawn(supervise(hub.clone()));
    let dns_supervisor = tokio::spawn(dns_supervise(hub.clone()));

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
    dns_supervisor.abort();
    result
}

#[cfg(windows)]
async fn serve_client(
    mut client: tokio::net::windows::named_pipe::NamedPipeServer,
    hub: Arc<Hub>,
) -> Result<(), String> {
    let mut line = String::new();
    {
        let mut reader = BufReader::new((&mut client).take(MAX_REQUEST_BYTES as u64 + 1));
        let read = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line)).await;
        match read {
            Ok(Ok(n)) if n > 0 => {}
            _ => return Ok(()),
        }
    }
    if !request_size_ok(line.len()) {
        return Err("pipe request exceeds size limit".into());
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
    let status = |s: ProcessStatus| json!({"ok": true, "status": s});
    match command {
        "ping" => json!({
            "ok": true,
            "service": SERVICE_NAME,
            "version": env!("CARGO_PKG_VERSION"),
            "pid": std::process::id(),
        }),
        "status" => {
            let (engine, proxy) = hub.statuses_local().await;
            json!({"ok": true, "engine": engine, "proxy": proxy})
        }
        "start_engine" => {
            hub.reload_settings();
            hub.engine_hold.store(false, Ordering::SeqCst);
            let _guard = hub.engine_lock.lock().await;
            if STOP.load(Ordering::SeqCst) {
                return json!({"ok": false, "error": "service is stopping"});
            }
            match hub.start_engine_process_locked().await {
                Ok(s) => status(s),
                Err(e) => {
                    hub.log(&format!("start_engine (pid {from_pid}) failed: {e}"));
                    json!({"ok": false, "error": e})
                }
            }
        }
        "start_candidate" => {
            hub.reload_settings();
            // Keep supervisor paused while autoselection cycles candidates.
            hub.engine_hold.store(true, Ordering::SeqCst);
            let engine_id = request
                .get("engine")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let strategy_id = request
                .get("strategy_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let template = request
                .get("template")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let Some(engine) = Engine::from_id(engine_id) else {
                return json!({"ok": false, "error": "unknown engine"});
            };
            let Some(candidate) = hub.resolve_candidate(engine, strategy_id, template) else {
                return json!({"ok": false, "error": "candidate strategy is not in catalog"});
            };
            let _guard = hub.engine_lock.lock().await;
            if STOP.load(Ordering::SeqCst) {
                return json!({"ok": false, "error": "service is stopping"});
            }
            let settings = hub.settings();
            match hub.start_strategy_locked(&settings, &candidate).await {
                Ok(s) => status(s),
                Err(e) => json!({"ok": false, "error": e}),
            }
        }
        "stop_engine" => {
            hub.engine_hold.store(true, Ordering::SeqCst);
            match hub.stop_engine_process().await {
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
            let _guard = hub.engine_lock.lock().await;
            if STOP.load(Ordering::SeqCst) {
                return json!({"ok": false, "error": "service is stopping"});
            }
            match hub.start_proxy_process_locked().await {
                Ok(s) => status(s),
                Err(e) => {
                    hub.log(&format!("start_proxy (pid {from_pid}) failed: {e}"));
                    json!({"ok": false, "error": e})
                }
            }
        }
        "stop_proxy" => {
            hub.proxy_hold.store(true, Ordering::SeqCst);
            match hub.stop_proxy_process().await {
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
            hub.dns.hold_all();
            if let Some(e) = hub.dns.stop_all(&hub.paths).await {
                hub.log(&format!("DNS stop cleanup error: {e}"));
            }
            hub.stop_all_processes().await;
            json!({"ok": true})
        }
        "ai_status" => {
            let status = hub.dns.status().await;
            json!({"ok": true, "status": status})
        }
        "ai_apply" => {
            hub.reload_settings();
            let settings = hub.settings();
            let status = hub.dns.apply_ai(&hub.paths, &settings).await;
            hub.log(&format!(
                "ai_apply pid={from_pid}: enabled={} running={} nrpt={} error={:?}",
                status.enabled, status.running, status.nrpt_rules, status.error
            ));
            json!({"ok": true, "status": status})
        }
        "ai_stop" => {
            hub.reload_settings();
            let settings = hub.settings();
            let status = hub.dns.stop_ai(&hub.paths, &settings).await;
            let cleanup = status.error.clone();
            json!({"ok": cleanup.is_none(), "status": status, "error": cleanup})
        }
        "meta_dns_apply" => {
            hub.reload_settings();
            let settings = hub.settings();
            hub.dns.apply_meta(&hub.paths, &settings).await;
            hub.log(&format!(
                "meta_dns_apply pid={from_pid}: enabled={}",
                settings.meta_horizon_dns
            ));
            json!({"ok": true})
        }
        "restore_legacy_dns" => {
            hub.reload_settings();
            let settings = hub.settings();
            if !manka_core::dns::legacy_active(&settings) {
                json!({"ok": true, "restored": false})
            } else {
                match manka_core::dns::restore_legacy(&settings).await {
                    Ok(()) => {
                        hub.log("legacy system DNS state restored by hubd");
                        json!({"ok": true, "restored": true})
                    }
                    Err(e) => {
                        hub.log(&format!("legacy system DNS restore failed: {e}"));
                        json!({"ok": false, "error": e})
                    }
                }
            }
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
            match manka_core::zapretgui::fetch_and_import(&hub.paths, &progress).await {
                Ok(report) => json!({"ok": true, "report": report}),
                Err(e) => json!({"ok": false, "error": e}),
            }
        }
        _ => json!({"ok": false, "error": format!("unknown command: {command}")}),
    }
}

fn request_size_ok(len: usize) -> bool {
    len > 0 && len <= MAX_REQUEST_BYTES
}

fn backoff_sec(failures: u32) -> i64 {
    let exponent = failures.saturating_sub(1).min(5);
    (60i64 * 2i64.pow(exponent)).min(1800)
}

async fn supervise(hub: Arc<Hub>) {
    let mut engine_failures = 0u32;
    let mut engine_retry_at = 0i64;
    let mut proxy_failures = 0u32;
    let mut proxy_retry_at = 0i64;
    tokio::time::sleep(Duration::from_secs(3)).await;
    loop {
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        hub.reload_settings();
        let settings = hub.settings();
        let now = manka_core::util::now_ms();

        if settings.enabled
            && !hub.engine_hold.load(Ordering::SeqCst)
            && now >= engine_retry_at
            && !hub.processes.engine_running().await
        {
            match hub.start_engine_process().await {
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
        } else if hub.processes.engine_running().await {
            engine_failures = 0;
        }

        if settings.tgws_enabled
            && !hub.proxy_hold.load(Ordering::SeqCst)
            && now >= proxy_retry_at
            && !hub
                .processes
                .proxy_status(&hub.paths.logs().join("tgws.log"))
                .await
                .running
        {
            match hub.start_proxy_process().await {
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
            .processes
            .proxy_status(&hub.paths.logs().join("tgws.log"))
            .await
            .running
        {
            proxy_failures = 0;
        }

        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

async fn dns_supervise(hub: Arc<Hub>) {
    let mut last_net = manka_core::network::current_key();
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
        let settings = hub.settings();
        let net = manka_core::network::current_key();
        let mut changed = started.elapsed() > Duration::from_secs(30);
        if !net.is_empty() && !last_net.is_empty() && net != last_net {
            changed = true;
        }
        if !net.is_empty() {
            last_net = net;
        }
        let _ = hub.dns.tick(&hub.paths, &settings, changed).await;
    }
}

fn main() {
    if let Err(e) = run_service() {
        manka_core::util::append_log(
            &Paths::detect().logs().join("hubd.log"),
            &format!("hubd stopped: {e}"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_request_limit_blocks_oversized_and_empty_payloads() {
        assert!(request_size_ok(1));
        assert!(request_size_ok(MAX_REQUEST_BYTES));
        assert!(!request_size_ok(MAX_REQUEST_BYTES + 1));
        assert!(!request_size_ok(0));
        assert_eq!(MAX_REQUEST_BYTES, 256 * 1024);
    }

    #[test]
    fn supervisor_backoff_is_bounded() {
        assert_eq!(backoff_sec(1), 60);
        assert_eq!(backoff_sec(2), 120);
        assert_eq!(backoff_sec(99), 1800);
    }
}
