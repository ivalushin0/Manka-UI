//! Optional `--ipset` support: a CIDR list for resources that are blocked by
//! address rather than by domain. The list is generated locally from DNS, not
//! downloaded from a third-party repository.

use std::net::{IpAddr, Ipv4Addr};

use crate::paths::Paths;

pub const DISCORD_DOMAINS: &[&str] = &[
    "discord.com",
    "discordapp.com",
    "discordapp.net",
    "discord.media",
    "discord.gg",
    "gateway.discord.gg",
    "cdn.discordapp.com",
    "media.discordapp.net",
];

pub const YOUTUBE_DOMAINS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "youtu.be",
    "googlevideo.com",
    "redirector.googlevideo.com",
    "youtubei.googleapis.com",
    "ytimg.com",
    "i.ytimg.com",
    "yt3.ggpht.com",
];

/// Keep comments and valid IPv4/IPv6 addresses or CIDR prefixes; drop
/// everything else. This is what the engine consumes, so a typo must not turn
/// into an empty/malformed `--ipset` file.
pub fn sanitize(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('#') {
            // The winws ipset parser expects addresses only; comments live in
            // the UI, not in the file consumed by the engine.
            continue;
        }
        let (addr, prefix) = match line.split_once('/') {
            Some((addr, prefix)) => (addr, Some(prefix)),
            None => (line, None),
        };
        let ip: IpAddr = addr
            .parse()
            .map_err(|_| format!("строка {}: «{}» не похоже на IP", idx + 1, line))?;
        if let Some(prefix) = prefix {
            let max = if ip.is_ipv4() { 32 } else { 128 };
            let value: u8 = prefix
                .parse()
                .map_err(|_| format!("строка {}: неверный префикс «{}»", idx + 1, prefix))?;
            if value > max {
                return Err(format!(
                    "строка {}: префикс /{value} больше /{max}",
                    idx + 1
                ));
            }
            out.push(format!("{ip}/{value}"));
        } else {
            out.push(ip.to_string());
        }
    }
    Ok(out)
}

pub fn save(paths: &Paths, text: &str) -> Result<usize, String> {
    let lines = sanitize(text)?;
    let body = lines.join("\n");
    crate::util::atomic_write(&crate::lists::ipset_file(paths), body.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(lines.iter().filter(|l| !l.starts_with('#')).count())
}

pub fn load(paths: &Paths) -> String {
    std::fs::read_to_string(crate::lists::ipset_file(paths)).unwrap_or_default()
}

/// Resolve the selected services and return one IPv4 address per line. DNS is
/// the only network operation; no external ipset database is fetched.
pub async fn build_for(kind: &str) -> Result<Vec<String>, String> {
    let domains: Vec<&str> = match kind {
        "discord" => DISCORD_DOMAINS.to_vec(),
        "youtube" => YOUTUBE_DOMAINS.to_vec(),
        "all" => DISCORD_DOMAINS
            .iter()
            .chain(YOUTUBE_DOMAINS.iter())
            .copied()
            .collect(),
        other => return Err(format!("неизвестный набор IPSet: {other}")),
    };
    let lookups = domains.into_iter().map(|domain| async move {
        tokio::time::timeout(
            std::time::Duration::from_secs(6),
            tokio::net::lookup_host((domain, 443)),
        )
        .await
        .ok()
        .and_then(|r| r.ok())
        .map(|list| {
            list.filter_map(|addr| match addr.ip() {
                IpAddr::V4(v4) => Some(v4),
                IpAddr::V6(_) => None,
            })
            .collect::<Vec<_>>()
        })
        .unwrap_or_default()
    });
    let mut ips: Vec<Ipv4Addr> = Vec::new();
    for list in futures_util::future::join_all(lookups).await {
        for v4 in list {
            if !ips.contains(&v4) {
                ips.push(v4);
            }
        }
    }
    ips.sort();
    Ok(ips.iter().map(|ip| format!("{ip}/32")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_and_rejects_bad_lines() {
        let lines = sanitize("# Discord\n1.2.3.4/32\n2001:db8::1/128\n10.0.0.0/8\n").unwrap();
        assert_eq!(lines.len(), 3);
        assert!(sanitize("nonsense").is_err());
        assert!(sanitize("1.2.3.4/40").is_err());
    }
}
