//! Cheap detection of optional third-party programs.
//!
//! `get_state` is polled by the UI every few seconds, so everything here uses
//! filesystem/registry checks first and only falls back to a process snapshot
//! when the usual install locations are missing. No console helper processes
//! are started from this module.

use std::path::PathBuf;

fn env_path(var: &str, rest: &[&str]) -> Option<PathBuf> {
    let root = std::env::var_os(var)?;
    let mut path = PathBuf::from(root);
    for part in rest {
        path.push(part);
    }
    Some(path)
}

/// Telegram Desktop installs its data in `%APPDATA%\Telegram Desktop`, keeps
/// the executable in Program Files, and registers the `tgnet:` protocol.
/// Portable builds only expose the running process, hence the last check.
pub fn telegram_installed() -> bool {
    if crate::util::reg_get_hkcu(r"Software\Classes\tgnet\shell\open\command", "").is_some() {
        return true;
    }
    let data_dirs = [
        env_path("APPDATA", &["Telegram Desktop", "tdata"]),
        env_path("LOCALAPPDATA", &["Telegram Desktop", "tdata"]),
    ];
    if data_dirs.into_iter().flatten().any(|p| p.is_dir()) {
        return true;
    }
    let exes = [
        env_path(
            "LOCALAPPDATA",
            &["Programs", "Telegram Desktop", "Telegram.exe"],
        ),
        env_path("ProgramFiles", &["Telegram Desktop", "Telegram.exe"]),
        env_path("ProgramFiles(x86)", &["Telegram Desktop", "Telegram.exe"]),
        env_path("ProgramFiles", &["Telegram", "Telegram.exe"]),
    ];
    if exes.into_iter().flatten().any(|p| p.is_file()) {
        return true;
    }
    !crate::util::find_processes(&["Telegram.exe"]).is_empty()
}

/// Official Cloudflare WARP places `warp-cli.exe` next to `warp-svc.exe`.
pub fn warp_cli() -> Option<PathBuf> {
    for var in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
        let Some(path) = env_path(var, &["Cloudflare", "Cloudflare WARP", "warp-cli.exe"]) else {
            continue;
        };
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_path_joins_parts() {
        std::env::set_var("MANKA_TEST_DIR", r"C:\Temp");
        let path = env_path("MANKA_TEST_DIR", &["a", "b.exe"]).unwrap();
        assert!(path.ends_with(r"a\b.exe"));
        std::env::remove_var("MANKA_TEST_DIR");
    }
}
