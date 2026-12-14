use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Where Manka keeps everything.
///
/// Release builds keep **all** data next to the program: `<install folder>\data`
/// (components, lists, settings, logs). Nothing is scattered across the user
/// profile — the folder chosen during installation is the single place where
/// Manka lives, and uninstalling it removes everything.
///
/// Dev builds (`cargo run`) keep `%LOCALAPPDATA%\MankaData` so they never
/// write into `target/`. `MANKA_DATA_DIR` overrides both (portable mode/tests).
#[derive(Clone, Debug)]
pub struct Paths {
    root: PathBuf,
}

impl Paths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn detect() -> Self {
        if let Ok(dir) = std::env::var("MANKA_DATA_DIR") {
            if !dir.trim().is_empty() {
                return Self::new(dir);
            }
        }
        let base = std::env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));

        #[cfg(not(debug_assertions))]
        let root = {
            let install_dir = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
                .unwrap_or_else(|| base.join("Manka"));
            install_dir.join("data")
        };
        #[cfg(debug_assertions)]
        let root = base.join("MankaData");

        // One-time migration of the old layouts: 0.4.x kept data in
        // `%LOCALAPPDATA%\MankaData`, pre-0.4 in `%LOCALAPPDATA%\Manka`.
        // Release builds move it into the install folder; dev builds keep
        // the current per-user location (the second call is then a no-op).
        migrate_into(&base.join("MankaData"), &root);
        migrate_into(&base.join("Manka"), &root);
        let paths = Self::new(root);
        migrate_user_files(&paths);
        paths
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// User-writable part of the data directory. Components, presets and kits
    /// stay admin-only; settings, hosts overrides and logs live here so the GUI
    /// can run without UAC while the SYSTEM service can still read them.
    pub fn user_dir(&self) -> PathBuf {
        self.root.join("user")
    }

    pub fn ensure(&self) -> io::Result<()> {
        for dir in [
            self.root.clone(),
            self.user_dir(),
            self.components(),
            self.kits(),
            self.lists(),
            self.store_lists(),
            self.logs(),
            self.results(),
            self.store_index(),
            self.temp(),
        ] {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    pub fn settings_file(&self) -> PathBuf {
        self.user_dir().join("settings.json")
    }

    /// Pre-0.10.1 layout; `detect` moves it into `user/` when possible.
    pub fn legacy_settings_file(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    /// User-editable hosts overrides served by the local DNS resolver.
    pub fn hosts_file(&self) -> PathBuf {
        self.user_dir().join("hosts.txt")
    }

    pub fn legacy_hosts_file(&self) -> PathBuf {
        self.root.join("hosts.txt")
    }

    pub fn presets_file(&self) -> PathBuf {
        self.root.join("presets.json")
    }

    /// Admin-only imported zapretgui presets and their resolved assets.
    pub fn zapretgui_dir(&self) -> PathBuf {
        self.root.join("zapretgui")
    }

    /// Imported zapretgui strategies, kept separate from `presets.json` so a
    /// refresh can replace them without touching the user's own strategies.
    pub fn zapretgui_strategies_file(&self) -> PathBuf {
        self.zapretgui_dir().join("strategies.json")
    }

    pub fn zapretgui_assets(&self) -> PathBuf {
        self.zapretgui_dir().join("assets")
    }

    /// Directory used for `$KIT`/`$GETCURRENTDIR()` while rendering a strategy:
    /// store kits live in `kits/<id>`, imported zapretgui presets live in
    /// `zapretgui/` next to their resolved `bin/`, `lists/`, `lua/` assets.
    pub fn strategy_kit_dir(&self, strategy: &crate::model::Strategy) -> Option<PathBuf> {
        if strategy.source == crate::model::Source::Zapretgui {
            Some(self.zapretgui_dir())
        } else {
            strategy.kit_id.as_ref().map(|id| self.kit(id))
        }
    }

    pub fn components(&self) -> PathBuf {
        self.root.join("components")
    }

    pub fn component(&self, id: &str) -> PathBuf {
        self.components().join(id)
    }

    pub fn current_file(&self, id: &str) -> PathBuf {
        self.component(id).join("current.json")
    }

    pub fn kits(&self) -> PathBuf {
        self.root.join("kits")
    }

    pub fn kit(&self, id: &str) -> PathBuf {
        self.kits().join(id)
    }

    pub fn lists(&self) -> PathBuf {
        self.root.join("lists")
    }

    /// Domain lists installed from the CDPI store. Keeping them apart from
    /// `lists/` prevents `manka-exclude.txt`, `effective-hostlist.txt` and
    /// Temporary files from being merged into the hostlist by accident.
    pub fn store_lists(&self) -> PathBuf {
        self.lists().join("store")
    }

    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn results(&self) -> PathBuf {
        self.root.join("results")
    }

    pub fn history_file(&self) -> PathBuf {
        self.results().join("history.json")
    }

    pub fn store_index(&self) -> PathBuf {
        self.root.join("store-index")
    }

    pub fn temp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    pub fn exclude_list(&self) -> PathBuf {
        self.lists().join("manka-exclude.txt")
    }

    /// Hosts that are allowed to be desynced (the bypass whitelist/blacklist
    /// in zapret terms: the list of blocked resources).
    pub fn hostlist_file(&self) -> PathBuf {
        self.lists().join("manka-hostlist.txt")
    }

    /// Directory of the installed zapret bundle (works for both engines).
    pub fn engine_dir(&self) -> Option<PathBuf> {
        let info: ComponentCurrent = crate::util::read_json(&self.current_file("zapret"))?;
        let dir = self.component("zapret").join(info.dir);
        if dir.join("winws2.exe").exists() || dir.join("winws.exe").exists() {
            Some(dir)
        } else {
            None
        }
    }

    pub fn tgws_exe(&self) -> Option<PathBuf> {
        let info: ComponentCurrent = crate::util::read_json(&self.current_file("tgws"))?;
        let dir = self.component("tgws").join(info.dir);
        find_exe(&dir, "tg-ws-proxy")
    }

    pub fn byedpi_exe(&self) -> Option<PathBuf> {
        let info: ComponentCurrent = crate::util::read_json(&self.current_file("byedpi"))?;
        let dir = self.component("byedpi").join(info.dir);
        find_exe(&dir, "ciadpi")
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct ComponentCurrent {
    pub version: String,
    pub dir: String,
    #[serde(default)]
    pub installed_at: i64,
    #[serde(default)]
    pub previous: Option<String>,
    /// SHA256 of the downloaded archive, as published by the source.
    #[serde(default)]
    pub archive_sha256: Option<String>,
    /// SHA256 of the main executable right after installation. The Doctor
    /// screen re-checks it to detect tampering with installed binaries.
    #[serde(default)]
    pub exe_sha256: Option<String>,
    /// Path of the main executable relative to `dir` (for the check above).
    #[serde(default)]
    pub exe_rel: Option<String>,
}

pub(crate) fn find_exe(dir: &Path, stem: &str) -> Option<PathBuf> {
    let direct = dir.join(format!("{stem}.exe"));
    if direct.exists() {
        return Some(direct);
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_exe(&path, stem) {
                return Some(found);
            }
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_lowercase().starts_with(&stem.to_lowercase()) && n.ends_with(".exe"))
            .unwrap_or(false)
        {
            return Some(path);
        }
    }
    None
}

pub fn write_current(paths: &Paths, id: &str, version: &str, dir: &str) -> io::Result<()> {
    write_current_full(paths, id, version, dir, None, None)
}

/// `write_current` plus integrity metadata (archive digest, executable hash).
pub fn write_current_full(
    paths: &Paths,
    id: &str,
    version: &str,
    dir: &str,
    archive_sha256: Option<String>,
    exe: Option<(&Path, &Path)>,
) -> io::Result<()> {
    let file = paths.current_file(id);
    let previous = crate::util::read_json::<ComponentCurrent>(&file)
        .map(|old| old.dir)
        .filter(|old| old != dir);
    let (exe_sha256, exe_rel) = match exe {
        Some((abs, base)) => (
            crate::util::sha256_file(abs).ok(),
            abs.strip_prefix(base)
                .ok()
                .map(|p| p.to_string_lossy().to_string()),
        ),
        None => (None, None),
    };
    crate::util::write_json(
        &file,
        &ComponentCurrent {
            version: version.to_string(),
            dir: dir.to_string(),
            installed_at: crate::util::now_ms(),
            previous,
            archive_sha256,
            exe_sha256,
            exe_rel,
        },
    )
}

pub fn read_current(paths: &Paths, id: &str) -> Option<ComponentCurrent> {
    crate::util::read_json(&paths.current_file(id))
}

/// Move the contents of an old data directory into the new one. Files are
/// renamed when both live on the same volume (instant even for hundreds of
/// megabytes of components) and copied otherwise. An existing new location
/// wins: migration never overwrites newer data.
fn migrate_user_files(paths: &Paths) {
    let user = paths.user_dir();
    if fs::create_dir_all(&user).is_err() {
        return;
    }
    for (old, new) in [
        (paths.legacy_settings_file(), paths.settings_file()),
        (paths.legacy_hosts_file(), paths.hosts_file()),
    ] {
        if !new.exists() && old.is_file() {
            // The old file is admin-owned; copy instead of rename so an
            // unprivileged GUI can complete the migration after an upgrade.
            let _ = fs::copy(old, new);
        }
    }
}

fn migrate_into(old: &Path, new: &Path) {
    if old == new || !old.is_dir() || new.join("settings.json").exists() {
        return;
    }
    if fs::create_dir_all(new).is_err() {
        return;
    }
    let Ok(entries) = fs::read_dir(old) else {
        return;
    };
    for entry in entries.flatten() {
        let src = entry.path();
        let dst = new.join(entry.file_name());
        if dst.exists() {
            continue;
        }
        if fs::rename(&src, &dst).is_ok() {
            continue;
        }
        // different volume — copy then drop the source
        if copy_dir(&src, &dst).is_ok() {
            if src.is_dir() {
                let _ = fs::remove_dir_all(&src);
            } else {
                let _ = fs::remove_file(&src);
            }
        }
    }
    // remove the old directory if everything moved out
    let _ = fs::remove_dir_all(old);
}

fn copy_dir(src: &Path, dst: &Path) -> io::Result<()> {
    if src.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_dir(&entry.path(), &dst.join(entry.file_name()))?;
        }
    } else {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_moves_old_layout_into_new_root() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        fs::create_dir_all(old.join("components")).unwrap();
        fs::write(old.join("settings.json"), b"{}").unwrap();
        fs::write(old.join("components").join("x.txt"), b"x").unwrap();

        migrate_into(&old, &new);

        assert!(new.join("settings.json").exists());
        assert!(new.join("components").join("x.txt").exists());
        assert!(
            !old.exists(),
            "old directory must be removed after migration"
        );
    }

    #[test]
    fn migrate_does_not_overwrite_existing_data() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("settings.json"), b"old").unwrap();
        fs::write(new.join("settings.json"), b"new").unwrap();

        migrate_into(&old, &new);

        assert_eq!(fs::read(new.join("settings.json")).unwrap(), b"new");
    }
}
