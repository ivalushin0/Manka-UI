#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The same executable is both the GUI and the LocalSystem service. SCM
    // starts it with `--hubd`; branch before Tauri initialises so no WebView2
    // window or single-instance plugin is created in service mode.
    if std::env::args().any(|arg| arg == "--hubd") {
        if let Err(e) = manka_lib::run_hubd() {
            // A service has no console; hubd.log is the only useful sink.
            manka_core::util::append_log(
                &manka_core::paths::Paths::detect().logs().join("hubd.log"),
                &format!("hubd stopped: {e}"),
            );
        }
        return;
    }
    manka_lib::run()
}
