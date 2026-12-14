//! Component providers: Zapret2 (winws2 + winws bundle) and the headless
//! tg-ws-proxy-rs Telegram proxy.
//!
//! Supply-chain rules:
//! * every URL is HTTPS on a fixed host;
//! * the Zapret bundle is downloaded by full commit SHA (immutable URL), never
//!   by a moving branch ref, so the version label always matches the content;
//! * release assets are verified against the SHA256 digest published by the
//!   GitHub API before anything is unpacked;
//! * the hash of the installed executable is recorded so the Doctor can later
//!   prove the binaries were not tampered with.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use zip::ZipArchive;

use crate::http::{download, github_head_commit, github_latest_release};
use crate::manifest::{self, ComponentManifest, Provider};
use crate::model::ComponentStatus;
use crate::paths::{self, Paths};
use crate::util::{sha256_file, verify_sha256};

pub use crate::http::{Progress, ProgressFn};

fn zip_entry_name(name: &str) -> Option<PathBuf> {
    // zip-slip guard: only relative normal components
    let path = Path::new(name);
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::Normal(c) => out.push(c),
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

/// Create a file, retrying briefly on sharing violations. A loaded WinDivert
/// driver keeps its own .sys locked; an antivirus may scan a fresh .exe. A
/// short retry rides out the transient cases, and a still-locked file gets a
/// human-readable message instead of a raw `os error 32`.
fn create_file_locked_aware(path: &Path) -> Result<File, String> {
    let mut last: Option<std::io::Error> = None;
    for _ in 0..3 {
        match File::create(path) {
            Ok(f) => return Ok(f),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
    }
    let e = last.expect("at least one attempt");
    let code = e.raw_os_error().unwrap_or(0);
    Err(if matches!(code, 5 | 32 | 33) {
        format!(
            "Файл {} занят другим процессом (обход ещё работает или драйвер WinDivert загружен). \
             Остановите обход и повторите установку; если файл держит зависший драйвер — перезагрузите ПК.",
            path.display()
        )
    } else {
        format!("не удалось записать {}: {e}", path.display())
    })
}

/// Target directory for a component version. If a previous copy cannot be
/// removed (locked files left by a crashed engine or a stuck WinDivert
/// driver), a fresh sibling directory is used instead of writing into the
/// locked one and failing mid-extraction.
fn prepare_dest_dir(base: &Path, name: &str) -> PathBuf {
    let mut dest = base.join(name);
    if dest.exists() {
        let _ = fs::remove_dir_all(&dest);
        if dest.exists() {
            dest = base.join(format!("{name}-r{}", crate::util::now_ms() / 1000));
        }
    }
    dest
}

pub(crate) fn extract_zip(
    zip_path: &Path,
    dest: &Path,
    prefix: Option<&str>,
) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = ZipArchive::new(file).map_err(|e| e.to_string())?;
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    // zip-bomb guard: the biggest legitimate bundle unpacks to ~150 MB
    let mut total_written: u64 = 0;
    const MAX_UNPACKED: u64 = 2 * 1024 * 1024 * 1024;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let raw = entry.name().map_err(|e| e.to_string())?.to_string();
        let rel = match prefix {
            Some(p) => match raw.strip_prefix(p) {
                Some(rest) => rest,
                None => continue,
            },
            None => raw.as_str(),
        };
        if rel.is_empty() {
            continue;
        }
        let Some(mut out) = zip_entry_name(rel) else {
            continue;
        };
        out = dest.join(out);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut f = create_file_locked_aware(&out)?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = entry.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            total_written += n as u64;
            if total_written > MAX_UNPACKED {
                return Err("Архив распаковывается в больше 2 ГБ — похоже на zip-бомбу".into());
            }
            std::io::Write::write_all(&mut f, &buf[..n]).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub(crate) fn find_prefix(zip_path: &Path, suffix: &str) -> Result<String, String> {
    let file = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = ZipArchive::new(file).map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.to_string();
        if let Some(idx) = name.find(suffix) {
            return Ok(name[..idx + suffix.len()].to_string());
        }
    }
    Err(format!("в архиве нет папки {suffix}"))
}

fn write_manifest_copy(paths: &Paths, manifest: &ComponentManifest) -> Result<(), String> {
    let dir = paths.component(&manifest.id);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(manifest).map_err(|e| e.to_string())?;
    fs::write(dir.join("component.json"), format!("{text}\n")).map_err(|e| e.to_string())
}

/// Write verified built-in `component.json` copies next to the installed
/// components. Called by the elevated GUI/service startup; failure on an
/// unprivileged run is harmless because the binary uses the embedded copies.
pub fn ensure_manifests(paths: &Paths) -> Result<(), String> {
    for manifest in manifest::builtin_manifests()? {
        write_manifest_copy(paths, &manifest)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- Zapret bundle

pub const ZAPRET_REPO: &str = "bol-van/zapret-win-bundle";

/// Full SHA of the bundle's `master` head. The installer downloads exactly
/// this commit, so the version label can never drift from the content
/// (no time-of-check/time-of-use window on a moving branch).
pub async fn latest_zapret_commit() -> Result<String, String> {
    let manifest = manifest::builtin_manifest("zapret")?;
    let Provider::ZipBundle { repo, branch, .. } = &manifest.provider else {
        return Err("Манифест Zapret должен использовать zip_bundle".into());
    };
    let sha = github_head_commit(repo, branch).await?;
    if sha.len() != 40 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("GitHub вернул некорректный sha: {sha}"));
    }
    Ok(sha)
}

/// Short human-facing version label of a bundle commit.
pub fn zapret_version_label(commit: &str) -> String {
    commit.chars().take(12).collect()
}

pub async fn latest_zapret_version() -> Result<String, String> {
    Ok(zapret_version_label(&latest_zapret_commit().await?))
}

pub fn zapret_version(paths: &Paths) -> Option<String> {
    paths::read_current(paths, "zapret").map(|c| c.version)
}

pub fn zapret_dir(paths: &Paths) -> Option<PathBuf> {
    paths.engine_dir()
}

/// Download the `zapret-winws` folder of the upstream bundle at `commit` and
/// switch `current` to it. The previous version stays on disk for rollback.
pub async fn install_zapret(
    paths: &Paths,
    commit: &str,
    progress: ProgressFn<'_>,
    force: bool,
) -> Result<String, String> {
    let manifest = manifest::builtin_manifest("zapret")?;
    let Provider::ZipBundle { repo, root, .. } = &manifest.provider else {
        return Err("Манифест Zapret должен использовать zip_bundle".into());
    };
    if commit.len() != 40 || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("Некорректный коммит Zapret: {commit}"));
    }
    let version = zapret_version_label(commit);
    let already = paths::read_current(paths, "zapret").map(|c| c.version);
    if !force && already.as_deref() == Some(version.as_str()) && paths.engine_dir().is_some() {
        return Ok(version);
    }

    let temp = paths.temp();
    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    let zip_path = temp.join(format!("zapret-bundle-{version}.zip"));
    let need_download = !zip_path.exists()
        || fs::metadata(&zip_path)
            .map(|m| m.len() < 1024)
            .unwrap_or(true);
    if need_download {
        progress(Progress {
            id: "zapret".into(),
            stage: "Скачивание Zapret2".into(),
            downloaded: 0,
            total: 0,
            percent: 0,
        });
        // immutable, content-addressed URL: exactly the commit we resolved
        let url = format!("https://codeload.github.com/{repo}/zip/{commit}");
        download(&url, &zip_path, progress, "zapret", "Скачивание Zapret2").await?;
    }
    // GitHub does not publish digests for codeload archives; we record the
    // hash so later reinstalls of the same commit can be compared.
    let archive_sha = sha256_file(&zip_path).map_err(|e| e.to_string())?;

    progress(Progress {
        id: "zapret".into(),
        stage: "Распаковка".into(),
        downloaded: 0,
        total: 0,
        percent: 100,
    });
    let prefix = if root.trim().is_empty() {
        None
    } else {
        Some(find_prefix(&zip_path, root)?)
    };
    let dest = prepare_dest_dir(&paths.component("zapret"), &version);
    extract_zip(&zip_path, &dest, prefix.as_deref())?;
    let exe = dest.join(&manifest.install.target);
    if !exe.exists() {
        return Err(format!("в архиве не найден {}", manifest.install.target));
    }
    let dir_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&version)
        .to_string();
    paths::write_current_full(
        paths,
        "zapret",
        &version,
        &dir_name,
        Some(archive_sha),
        Some((&exe, &dest)),
    )
    .map_err(|e| e.to_string())?;

    // keep the current and the previous version only
    cleanup_versions(
        &paths.component("zapret"),
        &dir_name,
        paths::read_current(paths, "zapret").and_then(|c| c.previous),
    );
    write_manifest_copy(paths, &manifest)?;
    let _ = fs::remove_file(&zip_path);
    Ok(version)
}

fn cleanup_versions(dir: &Path, current: &str, previous: Option<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !entry.path().is_dir() || name == current || Some(name) == previous {
            continue;
        }
        let _ = fs::remove_dir_all(entry.path());
    }
}

pub fn rollback_zapret(paths: &Paths) -> Result<String, String> {
    rollback(paths, "zapret", "Zapret")
}

pub fn rollback_tgws(paths: &Paths) -> Result<String, String> {
    rollback(paths, "tgws", "TG WS Proxy")
}

pub fn rollback_byedpi(paths: &Paths) -> Result<String, String> {
    rollback(paths, "byedpi", "ByeDPI")
}

fn rollback(paths: &Paths, id: &str, title: &str) -> Result<String, String> {
    let current = paths::read_current(paths, id).ok_or(format!("{title} не установлен"))?;
    let prev = current.previous.ok_or("Предыдущей версии нет")?;
    let dir = paths.component(id).join(&prev);
    if !dir.exists() {
        return Err("Предыдущая версия удалена".into());
    }
    // recompute the executable hash for the restored version so the Doctor
    // keeps verifying real binaries after a rollback
    let exe = if id == "zapret" {
        let p = dir.join("winws2.exe");
        p.exists().then_some(p)
    } else {
        find_exe_in(&dir)
    };
    paths::write_current_full(
        paths,
        id,
        &prev,
        &prev,
        None,
        exe.as_deref().map(|e| (e, dir.as_path())),
    )
    .map_err(|e| e.to_string())?;
    Ok(prev)
}

// ---------------------------------------------------------------- tg-ws-proxy-rs

pub const TGWS_REPO: &str = "valnesfjord/tg-ws-proxy-rs";

#[derive(Debug, Clone)]
pub struct Release {
    pub tag: String,
    pub asset: String,
    pub url: String,
    pub digest: Option<String>,
}

async fn latest_manifest_release(id: &str) -> Result<(ComponentManifest, Release), String> {
    let manifest = manifest::builtin_manifest(id)?;
    let Provider::GithubReleaseAsset {
        repo,
        asset_patterns,
    } = &manifest.provider
    else {
        return Err(format!("Манифест {id} не описывает GitHub release asset"));
    };
    let release = github_latest_release(repo).await?;
    let pick = asset_patterns.iter().find_map(|pattern| {
        release
            .assets
            .iter()
            .find(|a| manifest::wildcard_match(pattern, &a.name))
    });
    let pick = pick.ok_or_else(|| {
        format!(
            "В релизе {repo} {} нет подходящего ассета ({})",
            release.tag,
            asset_patterns.join(", ")
        )
    })?;
    let digest = pick.digest.clone().filter(|d| d.len() > "sha256:".len());
    Ok((
        manifest,
        Release {
            tag: release.tag,
            asset: pick.name.clone(),
            url: pick.url.clone(),
            digest,
        },
    ))
}

pub async fn latest_tgws_release() -> Result<Release, String> {
    Ok(latest_manifest_release("tgws").await?.1)
}

pub fn tgws_version(paths: &Paths) -> Option<String> {
    paths::read_current(paths, "tgws").map(|c| c.version)
}

pub async fn install_tgws(
    paths: &Paths,
    release: &Release,
    progress: ProgressFn<'_>,
    force: bool,
) -> Result<String, String> {
    let manifest = manifest::builtin_manifest("tgws")?;
    let already = tgws_version(paths);
    if !force && already.as_deref() == Some(release.tag.as_str()) && paths.tgws_exe().is_some() {
        return Ok(release.tag.clone());
    }

    let temp = paths.temp();
    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    let zip_path = temp.join(format!("tgws-{}.zip", release.tag));
    progress(Progress {
        id: "tgws".into(),
        stage: "Скачивание TG WS Proxy".into(),
        downloaded: 0,
        total: 0,
        percent: 0,
    });
    download(
        &release.url,
        &zip_path,
        progress,
        "tgws",
        "Скачивание TG WS Proxy",
    )
    .await?;
    // Refuse to install anything that does not match the digest GitHub
    // published for this exact asset: a swapped binary would otherwise run
    // with administrator rights.
    let digest = release
        .digest
        .as_deref()
        .ok_or("GitHub не вернул SHA256 для ассета — установка отменена")?;
    verify_sha256(&zip_path, digest)?;
    let archive_sha = sha256_file(&zip_path).map_err(|e| e.to_string())?;

    progress(Progress {
        id: "tgws".into(),
        stage: "Распаковка".into(),
        downloaded: 0,
        total: 0,
        percent: 100,
    });
    let dest = prepare_dest_dir(&paths.component("tgws"), &release.tag);
    extract_zip(&zip_path, &dest, None)?;
    let exe = find_exe_in(&dest).ok_or("В архиве не найден tg-ws-proxy.exe")?;
    let dir_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&release.tag)
        .to_string();
    paths::write_current_full(
        paths,
        "tgws",
        &release.tag,
        &dir_name,
        Some(archive_sha),
        Some((&exe, &dest)),
    )
    .map_err(|e| e.to_string())?;
    cleanup_versions(
        &paths.component("tgws"),
        &dir_name,
        paths::read_current(paths, "tgws").and_then(|c| c.previous),
    );
    write_manifest_copy(paths, &manifest)?;
    let _ = fs::remove_file(&zip_path);
    Ok(release.tag.clone())
}

// ---------------------------------------------------------------- ByeDPI (ciadpi)

pub async fn latest_byedpi_release() -> Result<Release, String> {
    Ok(latest_manifest_release("byedpi").await?.1)
}

pub fn byedpi_version(paths: &Paths) -> Option<String> {
    paths::read_current(paths, "byedpi").map(|c| c.version)
}

pub async fn install_byedpi(
    paths: &Paths,
    release: &Release,
    progress: ProgressFn<'_>,
    force: bool,
) -> Result<String, String> {
    let manifest = manifest::builtin_manifest("byedpi")?;
    let already = byedpi_version(paths);
    if !force && already.as_deref() == Some(release.tag.as_str()) && paths.byedpi_exe().is_some() {
        return Ok(release.tag.clone());
    }
    let temp = paths.temp();
    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    let zip_path = temp.join(format!("byedpi-{}.zip", release.tag));
    progress(Progress {
        id: "byedpi".into(),
        stage: "Скачивание ByeDPI".into(),
        downloaded: 0,
        total: 0,
        percent: 0,
    });
    download(
        &release.url,
        &zip_path,
        progress,
        "byedpi",
        "Скачивание ByeDPI",
    )
    .await?;
    let digest = release
        .digest
        .as_deref()
        .ok_or("GitHub не вернул SHA256 для ByeDPI — установка отменена")?;
    verify_sha256(&zip_path, digest)?;
    let archive_sha = sha256_file(&zip_path).map_err(|e| e.to_string())?;
    progress(Progress {
        id: "byedpi".into(),
        stage: "Распаковка".into(),
        downloaded: 0,
        total: 0,
        percent: 100,
    });
    let dest = prepare_dest_dir(&paths.component("byedpi"), &release.tag);
    extract_zip(&zip_path, &dest, None)?;
    let target = manifest.install.target.to_ascii_lowercase();
    let exe = find_exe_in(&dest)
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case(&target))
                .unwrap_or(false)
        })
        .or_else(|| paths::find_exe(&dest, "ciadpi"))
        .ok_or_else(|| format!("В архиве не найден {}", manifest.install.target))?;
    let dir_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&release.tag)
        .to_string();
    paths::write_current_full(
        paths,
        "byedpi",
        &release.tag,
        &dir_name,
        Some(archive_sha),
        Some((&exe, &dest)),
    )
    .map_err(|e| e.to_string())?;
    cleanup_versions(
        &paths.component("byedpi"),
        &dir_name,
        paths::read_current(paths, "byedpi").and_then(|c| c.previous),
    );
    write_manifest_copy(paths, &manifest)?;
    let _ = fs::remove_file(&zip_path);
    Ok(release.tag.clone())
}

fn find_exe_in(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_exe_in(&p) {
                return Some(found);
            }
        } else if p
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_lowercase().ends_with(".exe"))
            .unwrap_or(false)
        {
            return Some(p);
        }
    }
    None
}

// ---------------------------------------------------------------- status

pub fn status(paths: &Paths) -> Vec<ComponentStatus> {
    let z_cur = paths::read_current(paths, "zapret");
    let t_cur = paths::read_current(paths, "tgws");
    let b_cur = paths::read_current(paths, "byedpi");
    let engine_dir = paths.engine_dir();
    vec![
        ComponentStatus {
            id: "zapret".into(),
            name: "Zapret 2 (winws2 + winws)".into(),
            kind: "engine".into(),
            installed: engine_dir.is_some(),
            version: z_cur.as_ref().map(|c| c.version.clone()),
            latest: None,
            update_available: false,
            path: engine_dir.map(|p| p.to_string_lossy().to_string()),
            note: Some("Официальный бандл bol-van/zapret-win-bundle".into()),
        },
        ComponentStatus {
            id: "tgws".into(),
            name: "TG WS Proxy (Rust, headless)".into(),
            kind: "proxy".into(),
            installed: paths.tgws_exe().is_some(),
            version: t_cur.as_ref().map(|c| c.version.clone()),
            latest: None,
            update_available: false,
            path: paths.tgws_exe().map(|p| p.to_string_lossy().to_string()),
            note: Some("MTProto-прокси без трея, 127.0.0.1:1443".into()),
        },
        ComponentStatus {
            id: "byedpi".into(),
            name: "ByeDPI (ciadpi)".into(),
            kind: "engine".into(),
            installed: paths.byedpi_exe().is_some(),
            version: b_cur.as_ref().map(|c| c.version.clone()),
            latest: None,
            update_available: false,
            path: paths.byedpi_exe().map(|p| p.to_string_lossy().to_string()),
            note: Some("Локальный SOCKS5-движок (hufrea/byedpi)".into()),
        },
        // Cloudflare WARP is an external program with its own service and
        // driver. Manka only detects and controls it, never bundles it.
        ComponentStatus {
            id: "warp".into(),
            name: "Cloudflare WARP".into(),
            kind: "tunnel".into(),
            installed: crate::detect::warp_cli().is_some(),
            version: None,
            latest: None,
            update_available: false,
            path: crate::detect::warp_cli().map(|p| p.to_string_lossy().to_string()),
            note: Some("Официальный клиент Cloudflare, отдельная установка".into()),
        },
    ]
}

pub async fn check_updates(paths: &Paths) -> Vec<ComponentStatus> {
    let mut list = status(paths);
    let latest_z = latest_zapret_version().await.ok();
    let latest_t = latest_tgws_release().await.ok().map(|r| r.tag);
    let latest_b = latest_byedpi_release().await.ok().map(|r| r.tag);
    for item in &mut list {
        let (latest, current) = match item.id.as_str() {
            "zapret" => (latest_z.clone(), item.version.clone()),
            "tgws" => (latest_t.clone(), item.version.clone()),
            "byedpi" => (latest_b.clone(), item.version.clone()),
            _ => (None, None),
        };
        item.latest = latest.clone();
        item.update_available = match (&latest, &current) {
            (Some(l), Some(c)) => l != c,
            (Some(_), None) => true,
            _ => false,
        };
    }
    list
}

// ---------------------------------------------------------------- integrity

#[derive(Debug, Clone, serde::Serialize)]
pub struct IntegrityCheck {
    pub id: String,
    /// true — hash matches; false — mismatch; None — no baseline recorded yet
    pub ok: Option<bool>,
    pub detail: String,
}

/// Re-hash the installed executables and compare them with the values recorded
/// at install time. Detects binaries replaced after installation (the classic
/// "антивирус ругается — это точно наша сборка?" question).
pub fn verify_installed(paths: &Paths) -> Vec<IntegrityCheck> {
    let mut out = Vec::new();
    for (id, title) in [
        ("zapret", "Zapret (winws2.exe)"),
        ("tgws", "TG WS Proxy"),
        ("byedpi", "ByeDPI (ciadpi.exe)"),
    ] {
        let Some(cur) = paths::read_current(paths, id) else {
            out.push(IntegrityCheck {
                id: id.into(),
                ok: None,
                detail: format!("{title}: не установлен"),
            });
            continue;
        };
        let (Some(expected), Some(rel)) = (cur.exe_sha256.clone(), cur.exe_rel.clone()) else {
            out.push(IntegrityCheck {
                id: id.into(),
                ok: None,
                detail: format!("{title}: контрольная сумма не записана (установлено старой версией) — переустановите компонент"),
            });
            continue;
        };
        let exe = paths.component(id).join(&cur.dir).join(&rel);
        match sha256_file(&exe) {
            Ok(actual) if actual.eq_ignore_ascii_case(&expected) => out.push(IntegrityCheck {
                id: id.into(),
                ok: Some(true),
                detail: format!("{title}: целостность подтверждена ({}…)", &actual[..12]),
            }),
            Ok(actual) => out.push(IntegrityCheck {
                id: id.into(),
                ok: Some(false),
                detail: format!(
                    "{title}: ХЭШ НЕ СОВПАДАЕТ (был {expected}, стал {actual}). Переустановите компонент!"
                ),
            }),
            Err(e) => out.push(IntegrityCheck {
                id: id.into(),
                ok: Some(false),
                detail: format!("{title}: не удалось прочитать {rel}: {e}"),
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn zip_entry_name_blocks_traversal() {
        assert!(zip_entry_name("dir/file.txt").is_some());
        assert!(zip_entry_name("file.txt").is_some());
        assert!(zip_entry_name("../evil.exe").is_none());
        assert!(zip_entry_name("a/../../evil.exe").is_none());
        assert!(zip_entry_name("a/./b.txt").is_some());
        // absolute paths are rejected
        assert!(zip_entry_name("C:/Windows/evil.exe").is_none());
        assert!(zip_entry_name("/etc/passwd").is_none());
    }

    #[tokio::test]
    #[ignore = "network: reads the latest ByeDPI release page"]
    async fn live_byedpi_release_resolves_windows_asset_and_digest() {
        let release = latest_byedpi_release().await.expect("release");
        assert!(release.asset.contains("x86_64"));
        assert!(release
            .digest
            .as_deref()
            .unwrap_or_default()
            .starts_with("sha256:"));
    }

    #[test]
    fn extract_zip_writes_only_inside_dest() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("test.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("ok.txt", opts).unwrap();
            zip.write_all(b"fine").unwrap();
            zip.start_file("../evil.txt", opts).unwrap();
            zip.write_all(b"bad").unwrap();
            zip.finish().unwrap();
        }
        let dest = dir.path().join("out");
        extract_zip(&zip_path, &dest, None).unwrap();
        assert!(dest.join("ok.txt").exists());
        assert!(!dir.path().join("evil.txt").exists());
    }
}
