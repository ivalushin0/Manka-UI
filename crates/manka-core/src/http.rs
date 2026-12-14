//! Shared HTTP helpers for component providers and the strategy store.
//!
//! All downloads go over HTTPS to fixed hosts (github.com / codeload /
//! release assets). Release metadata is read from the public GitHub release
//! page, so normal use never exhausts the 60-requests/hour REST API quota.
//! Anything executable is additionally verified against the SHA256 digest
//! published by GitHub before it is unpacked or started.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

use futures_util::StreamExt;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;

pub const USER_AGENT: &str = concat!("Manka-UI/", env!("CARGO_PKG_VERSION"), " (Windows)");

#[derive(Clone, Debug, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct Progress {
    pub id: String,
    pub stage: String,
    #[ts(type = "number")]
    pub downloaded: u64,
    #[ts(type = "number")]
    pub total: u64,
    pub percent: u32,
}

pub type ProgressFn<'a> = &'a (dyn Fn(Progress) + Send + Sync);

pub fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(std::time::Duration::from_secs(20))
            .timeout(std::time::Duration::from_secs(300))
            // Use Schannel (native-tls) for downloads as well. The rustls
            // fingerprint is not what GitHub/browsers send, and on some providers
            // the codeload connection opened but never delivered a byte — the
            // Zapret component download sat at 0% forever. Schannel matches the
            // browser that can download the same archive.
            .use_native_tls()
            .build()
            .expect("http client")
    })
}

pub async fn get_json(url: &str) -> Result<Value, String> {
    let resp = client()
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("{url}: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{url}: HTTP {status}"));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| format!("{url}: {e}"))
}

#[derive(Clone, Debug)]
pub struct GithubAsset {
    pub name: String,
    pub url: String,
    /// `sha256:<hex>` exactly as GitHub renders it on the release page.
    pub digest: Option<String>,
}

#[derive(Clone, Debug)]
pub struct GithubRelease {
    pub tag: String,
    pub assets: Vec<GithubAsset>,
}

fn valid_repo_part(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value != "."
        && value != ".."
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    matches!((parts.next(), parts.next(), parts.next()), (Some(owner), Some(name), None)
        if valid_repo_part(owner) && valid_repo_part(name))
}

fn release_tag_from(html: &str, final_url: &str) -> Option<String> {
    if let Some(url) = final_url.split("/releases/tag/").nth(1) {
        let tag = url.split(['?', '#', '/']).next().unwrap_or("");
        if !tag.is_empty() {
            return Some(tag.to_string());
        }
    }
    // The page contains the tag many times in links and in the embedded
    // React data; the first real tag is stable across GitHub layouts.
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"releases/tag/([A-Za-z0-9._-]+)").expect("tag regex"));
    re.captures(html)
        .map(|caps| caps[1].to_string())
        .filter(|tag| tag != "latest")
}

fn parse_commit(html: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"/commit/([a-f0-9]{40})").expect("commit regex"));
    re.captures(html).map(|caps| caps[1].to_string())
}

fn parse_release_assets(html: &str) -> Vec<GithubAsset> {
    static LI_RE: OnceLock<Regex> = OnceLock::new();
    static HREF_RE: OnceLock<Regex> = OnceLock::new();
    static DIGEST_RE: OnceLock<Regex> = OnceLock::new();
    let li_re = LI_RE.get_or_init(|| Regex::new(r"(?s)<li\b.*?</li>").expect("asset list regex"));
    let href_re = HREF_RE.get_or_init(|| {
        Regex::new(r#"href="([^"]*?/releases/download/[^"]+)""#).expect("asset href regex")
    });
    let digest_re = DIGEST_RE
        .get_or_init(|| Regex::new(r"sha256:([a-fA-F0-9]{64})").expect("asset digest regex"));
    let mut out: Vec<GithubAsset> = Vec::new();
    for block in li_re.find_iter(html) {
        let text = block.as_str();
        let Some(caps) = href_re.captures(text) else {
            continue;
        };
        let href = caps[1].to_string();
        let name = href
            .rsplit('/')
            .next()
            .unwrap_or("asset")
            .split(['?', '#'])
            .next()
            .unwrap_or("asset")
            .to_string();
        if out.iter().any(|a| a.name == name) {
            continue;
        }
        let digest = digest_re
            .captures(text)
            .map(|c| format!("sha256:{}", c[1].to_lowercase()));
        let url = if href.starts_with("https://") {
            href
        } else if href.starts_with('/') {
            format!("https://github.com{href}")
        } else {
            format!("https://github.com/{href}")
        };
        out.push(GithubAsset { name, url, digest });
    }
    out
}

/// Read the latest release metadata from the public GitHub release page.
///
/// The REST API allows only 60 unauthenticated requests per hour, and a desktop
/// app that checks components and installs store entries burns that quickly;
/// users saw `HTTP 403 Forbidden` on every store install. The HTML page is not
/// rate-limited the same way and renders the same SHA256 digest for every
/// asset, so parsing it keeps the integrity check without the API quota.
pub async fn github_latest_release(repo: &str) -> Result<GithubRelease, String> {
    if !valid_repo(repo) {
        return Err(format!("Некорректный GitHub-репозиторий: {repo}"));
    }
    match github_latest_release_html(repo).await {
        Ok(rel) => Ok(rel),
        Err(html_err) => github_latest_release_api(repo).await.map_err(|_| html_err),
    }
}

async fn github_latest_release_html(repo: &str) -> Result<GithubRelease, String> {
    let latest_url = format!("https://github.com/{repo}/releases/latest");
    let resp = client()
        .get(&latest_url)
        .header("Accept", "text/html")
        .send()
        .await
        .map_err(|e| format!("{latest_url}: {e}"))?;
    let status = resp.status();
    let final_url = resp.url().to_string();
    if !status.is_success() {
        return Err(format!("{latest_url}: HTTP {status}"));
    }
    let html = resp
        .text()
        .await
        .map_err(|e| format!("{latest_url}: {e}"))?;
    let tag = release_tag_from(&html, &final_url)
        .ok_or_else(|| format!("{repo}: не удалось определить тег последнего релиза"))?;
    let assets_url = format!("https://github.com/{repo}/releases/expanded_assets/{tag}");
    let assets_resp = client()
        .get(&assets_url)
        .header("Accept", "text/html")
        .send()
        .await
        .map_err(|e| format!("{assets_url}: {e}"))?;
    let assets_status = assets_resp.status();
    if !assets_status.is_success() {
        return Err(format!("{assets_url}: HTTP {assets_status}"));
    }
    let assets_html = assets_resp
        .text()
        .await
        .map_err(|e| format!("{assets_url}: {e}"))?;
    let assets = parse_release_assets(&assets_html);
    if assets.is_empty() {
        return Err(format!("{repo} {tag}: в релизе нет файлов"));
    }
    Ok(GithubRelease { tag, assets })
}

async fn github_latest_release_api(repo: &str) -> Result<GithubRelease, String> {
    let json = get_json(&format!(
        "https://api.github.com/repos/{repo}/releases/latest"
    ))
    .await?;
    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{repo}: missing tag_name"))?
        .to_string();
    let assets = json
        .get("assets")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    let name = a.get("name")?.as_str()?.to_string();
                    let url = a.get("browser_download_url")?.as_str()?.to_string();
                    let digest = a.get("digest").and_then(|v| v.as_str()).map(str::to_string);
                    Some(GithubAsset { name, url, digest })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if assets.is_empty() {
        return Err(format!("{repo} {tag}: в релизе нет файлов"));
    }
    Ok(GithubRelease { tag, assets })
}

/// Head commit of a branch from the commits HTML page (no REST API quota),
/// with REST API fallback if GitHub changes HTML markup.
pub async fn github_head_commit(repo: &str, branch: &str) -> Result<String, String> {
    if !valid_repo(repo) || !valid_repo_part(branch) {
        return Err(format!("Некорректный GitHub-репозиторий: {repo}@{branch}"));
    }
    let url = format!("https://github.com/{repo}/commits/{branch}");
    let html_res = async {
        let resp = client()
            .get(&url)
            .header("Accept", "text/html")
            .send()
            .await
            .map_err(|e| format!("{url}: {e}"))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("{url}: HTTP {status}"));
        }
        let html = resp.text().await.map_err(|e| format!("{url}: {e}"))?;
        parse_commit(&html).ok_or_else(|| format!("{url}: не удалось найти SHA коммита"))
    }
    .await;
    match html_res {
        Ok(sha) => Ok(sha),
        Err(html_err) => {
            let api_url = format!("https://api.github.com/repos/{repo}/commits/{branch}");
            match get_json(&api_url).await {
                Ok(v) => v
                    .get("sha")
                    .and_then(|s| s.as_str())
                    .map(str::to_string)
                    .ok_or(html_err),
                Err(_) => Err(html_err),
            }
        }
    }
}

/// Download a text file (domain lists) with a hard size limit.
pub async fn get_text(url: &str, max_bytes: u64) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err(format!("Отказ от небезопасного URL: {url}"));
    }
    let resp = client()
        .get(url)
        .send()
        .await
        .map_err(|e| format!("{url}: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{url}: HTTP {status}"));
    }
    if resp.content_length().unwrap_or(0) > max_bytes {
        return Err(format!("{url}: файл больше {} КБ", max_bytes / 1024));
    }
    let bytes = resp.bytes().await.map_err(|e| format!("{url}: {e}"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!("{url}: файл больше {} КБ", max_bytes / 1024));
    }
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

pub async fn download(
    url: &str,
    dest: &Path,
    progress: ProgressFn<'_>,
    id: &str,
    stage: &str,
) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err(format!("Отказ от небезопасного URL: {url}"));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let resp = client()
        .get(url)
        .send()
        .await
        .map_err(|e| format!("{url}: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{url}: HTTP {status}"));
    }
    let total = resp.content_length().unwrap_or(0);
    let mut stream = resp.bytes_stream();
    let mut file = File::create(dest).map_err(|e| e.to_string())?;
    let mut downloaded: u64 = 0;
    let mut last_pct: u32 = 101;
    let mut last_report_bytes: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("{url}: {e}"))?;
        downloaded += chunk.len() as u64;
        // zip-bomb / runaway guard: no component archive is anywhere near 1 GiB
        if downloaded > 1024 * 1024 * 1024 {
            drop(file);
            let _ = fs::remove_file(dest);
            return Err(format!("{url}: файл больше 1 ГБ, загрузка прервана"));
        }
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        let pct = if total > 0 {
            ((downloaded as f64 / total as f64) * 100.0) as u32
        } else {
            0
        };
        // Codeload answers without Content-Length. Reporting percent-only
        // progress then never updated after the first chunk, so the UI looked
        // frozen at "0 bytes". With an unknown total, tick every 512 KiB and
        // let the UI render the downloaded byte count.
        let report = if total > 0 {
            pct != last_pct
        } else {
            downloaded.saturating_sub(last_report_bytes) >= 512 * 1024
        };
        if report {
            last_pct = pct;
            last_report_bytes = downloaded;
            progress(Progress {
                id: id.to_string(),
                stage: stage.to_string(),
                downloaded,
                total,
                percent: pct,
            });
        }
    }
    if downloaded != last_report_bytes {
        progress(Progress {
            id: id.to_string(),
            stage: stage.to_string(),
            downloaded,
            total,
            percent: if total > 0 { 100 } else { 0 },
        });
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_release_asset_digest() {
        let html = r#"
            <ul>
              <li class="Box-row">
                <a href="/Storik4pro/zapret-discord-youtube/releases/download/1.10.3/zapret-discord-youtube.zip">zip</a>
                <span>sha256:6011a757c9755cc27b8026f2ccc823a0a6c3045df8efc5853624f4c5b085e86a</span>
              </li>
            </ul>
        "#;
        let assets = parse_release_assets(html);
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].name, "zapret-discord-youtube.zip");
        assert_eq!(
            assets[0].url,
            "https://github.com/Storik4pro/zapret-discord-youtube/releases/download/1.10.3/zapret-discord-youtube.zip"
        );
        assert_eq!(
            assets[0].digest.as_deref(),
            Some("sha256:6011a757c9755cc27b8026f2ccc823a0a6c3045df8efc5853624f4c5b085e86a")
        );
    }

    #[test]
    fn parses_tag_and_commit() {
        let html = r#"<a href="https://github.com/o/r/releases/tag/1.10.3">x</a>"#;
        assert_eq!(release_tag_from(html, "").as_deref(), Some("1.10.3"));
        assert_eq!(
            release_tag_from("", "https://github.com/o/r/releases/tag/v2.0.1").as_deref(),
            Some("v2.0.1")
        );
        let commit = r#"<a href="/bol-van/zapret-win-bundle/commit/caf11b2d799325453e7eb9faa7217f771a268bfb">c</a>"#;
        assert_eq!(
            parse_commit(commit).as_deref(),
            Some("caf11b2d799325453e7eb9faa7217f771a268bfb")
        );
    }

    #[test]
    fn validates_github_repo_names() {
        assert!(valid_repo("owner/repo"));
        assert!(valid_repo("owner/repo.name_1"));
        assert!(!valid_repo("owner"));
        assert!(!valid_repo("owner/repo/extra"));
        assert!(!valid_repo("../repo"));
        assert!(!valid_repo("owner/repo?x"));
    }
}
