//! Local DNS resolver run by MankaHubd.
//!
//! Windows DNS is redirected to 127.0.0.1/::1. The resolver answers from the
//! user's hosts overrides, drops AAAA queries when requested, and forwards the
//! rest over DNS-over-HTTPS (userspace, so it works on Windows 10 too) with a
//! UDP fallback when the DoH endpoint is unreachable.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;

#[derive(Clone, Debug, Default)]
pub struct Hosts {
    v4: HashMap<String, Vec<Ipv4Addr>>,
    v6: HashMap<String, Vec<Ipv6Addr>>,
}

impl Hosts {
    fn contains(&self, name: &str) -> bool {
        self.v4.contains_key(name) || self.v6.contains_key(name)
    }
}

/// Parse a hosts file (`IP host [alias...]`, `#` comments). Unlike the Windows
/// hosts file, every line is validated so a typo in the UI is rejected instead
/// of silently changing nothing.
pub fn parse_hosts(text: &str) -> Result<Hosts, String> {
    let mut hosts = Hosts::default();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let ip_text = parts
            .next()
            .ok_or_else(|| format!("строка {}: нет IP", index + 1))?;
        let ip: std::net::IpAddr = ip_text
            .parse()
            .map_err(|_| format!("строка {}: некорректный IP {ip_text}", index + 1))?;
        let mut names = 0usize;
        for name in parts {
            let name = name.trim().trim_end_matches('.').to_ascii_lowercase();
            if name.is_empty()
                || name.len() > 253
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_')
            {
                return Err(format!("строка {}: некорректное имя {name}", index + 1));
            }
            names += 1;
            match ip {
                std::net::IpAddr::V4(v4) => {
                    let list = hosts.v4.entry(name).or_default();
                    if !list.contains(&v4) {
                        list.push(v4);
                    }
                }
                std::net::IpAddr::V6(v6) => {
                    let list = hosts.v6.entry(name).or_default();
                    if !list.contains(&v6) {
                        list.push(v6);
                    }
                }
            }
        }
        if names == 0 {
            return Err(format!("строка {}: нет имени для {ip}", index + 1));
        }
    }
    Ok(hosts)
}

#[derive(Clone, Debug)]
pub struct ResolverConfig {
    pub doh_url: Option<String>,
    pub upstream: SocketAddr,
    pub block_aaaa: bool,
    pub hosts_path: PathBuf,
    /// 53 in production; tests use a high port.
    pub port: u16,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct ResolverStatus {
    pub running: bool,
    pub bound: Vec<String>,
    pub error: Option<String>,
    pub doh: bool,
    pub hosts_error: Option<String>,
}

fn set_status(status: &Arc<Mutex<ResolverStatus>>, update: impl FnOnce(&mut ResolverStatus)) {
    if let Ok(mut slot) = status.lock() {
        update(&mut slot);
    }
}

#[derive(Debug)]
struct Question {
    id: u16,
    flags: u16,
    qname: String,
    qtype: u16,
    qclass: u16,
    qend: usize,
}

fn read_name(packet: &[u8], mut pos: usize) -> Option<(String, usize)> {
    let mut labels: Vec<String> = Vec::new();
    let mut end = pos;
    let mut jumped = false;
    let mut steps = 0usize;
    loop {
        if pos >= packet.len() {
            return None;
        }
        let len = packet[pos];
        if len == 0 {
            if !jumped {
                end = pos + 1;
            }
            break;
        }
        if len & 0xC0 == 0xC0 {
            if pos + 1 >= packet.len() {
                return None;
            }
            let ptr = (((len as usize) & 0x3F) << 8) | packet[pos + 1] as usize;
            if !jumped {
                end = pos + 2;
                jumped = true;
            }
            pos = ptr;
            steps += 1;
            if steps > 32 {
                return None;
            }
            continue;
        }
        if len & 0xC0 != 0 {
            return None;
        }
        let len = len as usize;
        if pos + 1 + len > packet.len() {
            return None;
        }
        labels.push(String::from_utf8_lossy(&packet[pos + 1..pos + 1 + len]).to_ascii_lowercase());
        pos += 1 + len;
    }
    if labels.is_empty() {
        return Some((String::new(), end));
    }
    Some((labels.join("."), end))
}

fn parse_question(packet: &[u8]) -> Option<Question> {
    if packet.len() < 12 {
        return None;
    }
    let id = u16::from_be_bytes([packet[0], packet[1]]);
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    if flags & 0x8000 != 0 {
        return None; // a query, not a response
    }
    let qd = u16::from_be_bytes([packet[4], packet[5]]);
    if qd != 1 {
        return None;
    }
    let (qname, pos) = read_name(packet, 12)?;
    if qname.is_empty() || pos + 4 > packet.len() {
        return None;
    }
    let qtype = u16::from_be_bytes([packet[pos], packet[pos + 1]]);
    let qclass = u16::from_be_bytes([packet[pos + 2], packet[pos + 3]]);
    Some(Question {
        id,
        flags,
        qname,
        qtype,
        qclass,
        qend: pos + 4,
    })
}

fn build_reply(query: &[u8], q: &Question, rcode: u8, answers: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(128 + answers.len() * 32);
    out.extend_from_slice(&q.id.to_be_bytes());
    let rd = q.flags & 0x0100;
    let opcode = q.flags & 0x7800;
    let flags = 0x8000u16 | opcode | rd | 0x0080 | (rcode as u16 & 0x0F);
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&(answers.len() as u16).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&query[12..q.qend]);
    for (rtype, rdata) in answers {
        out.extend_from_slice(&[0xC0, 0x0C]);
        out.extend_from_slice(&rtype.to_be_bytes());
        out.extend_from_slice(&q.qclass.to_be_bytes());
        out.extend_from_slice(&60u32.to_be_bytes());
        out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        out.extend_from_slice(rdata);
    }
    out
}

fn hosts_answers(hosts: &Hosts, q: &Question) -> Option<Vec<(u16, Vec<u8>)>> {
    if q.qclass != 1 || (q.qtype != 1 && q.qtype != 28) || !hosts.contains(&q.qname) {
        return None;
    }
    let answers = match q.qtype {
        1 => hosts
            .v4
            .get(&q.qname)
            .map(|ips| ips.iter().map(|ip| (1u16, ip.octets().to_vec())).collect())
            .unwrap_or_default(),
        28 => hosts
            .v6
            .get(&q.qname)
            .map(|ips| ips.iter().map(|ip| (28u16, ip.octets().to_vec())).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    Some(answers)
}

async fn doh_forward(
    client: &Option<reqwest::Client>,
    url: &str,
    packet: &[u8],
) -> Option<Vec<u8>> {
    let client = client.as_ref()?;
    let response = client
        .post(url)
        .header("content-type", "application/dns-message")
        .header("accept", "application/dns-message")
        .body(packet.to_vec())
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut body = response.bytes().await.ok()?.to_vec();
    if body.len() < 12 || body[2] & 0x80 == 0 {
        return None;
    }
    body[0] = packet[0];
    body[1] = packet[1];
    Some(body)
}

async fn udp_forward(upstream: SocketAddr, packet: &[u8]) -> Option<Vec<u8>> {
    let bind: SocketAddr = if upstream.is_ipv6() {
        "[::]:0".parse().ok()?
    } else {
        "0.0.0.0:0".parse().ok()?
    };
    let socket = UdpSocket::bind(bind).await.ok()?;
    socket.send_to(packet, upstream).await.ok()?;
    let mut buf = vec![0u8; 4096];
    let (n, _) = tokio::time::timeout(Duration::from_secs(3), socket.recv_from(&mut buf))
        .await
        .ok()?
        .ok()?;
    if n < 12 || buf[2] & 0x80 == 0 {
        return None;
    }
    buf.truncate(n);
    Some(buf)
}

async fn handle_message(
    packet: &[u8],
    config: &ResolverConfig,
    hosts: &Hosts,
    client: &Option<reqwest::Client>,
) -> Option<Vec<u8>> {
    let q = parse_question(packet)?;
    if q.qtype == 28 && config.block_aaaa {
        return Some(build_reply(packet, &q, 0, &[]));
    }
    if let Some(answers) = hosts_answers(hosts, &q) {
        return Some(build_reply(packet, &q, 0, &answers));
    }
    if let Some(url) = &config.doh_url {
        if let Some(reply) = doh_forward(client, url, packet).await {
            return Some(reply);
        }
    }
    if let Some(mut reply) = udp_forward(config.upstream, packet).await {
        reply[0] = packet[0];
        reply[1] = packet[1];
        return Some(reply);
    }
    Some(build_reply(packet, &q, 2, &[]))
}

fn load_hosts(path: &PathBuf) -> (Hosts, Option<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => match parse_hosts(&text) {
            Ok(hosts) => (hosts, None),
            Err(e) => (Hosts::default(), Some(e)),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Hosts::default(), None),
        Err(e) => (Hosts::default(), Some(format!("hosts.txt: {e}"))),
    }
}

/// Bind 127.0.0.1:port (and ::1 when available) and serve until `stop` is
/// dropped or triggered. The caller owns the matching sender and updates
/// `status` when stopping.
pub async fn serve(
    config: ResolverConfig,
    status: Arc<Mutex<ResolverStatus>>,
    mut stop: watch::Receiver<()>,
) {
    let port = config.port;
    let v4_addr = SocketAddr::from(([127, 0, 0, 1], port));
    let udp4 = match UdpSocket::bind(v4_addr).await {
        Ok(socket) => socket,
        Err(e) => {
            set_status(&status, |s| {
                s.running = false;
                s.error = Some(format!("не удалось занять 127.0.0.1:{port}: {e}"));
            });
            return;
        }
    };
    let tcp4 = TcpListener::bind(v4_addr).await.ok();
    let mut bound = vec![format!("127.0.0.1:{port}")];
    let mut udp6 = None;
    let mut tcp6 = None;
    if let Ok(socket) = UdpSocket::bind(("::1", port)).await {
        bound.push(format!("[::1]:{port}"));
        udp6 = Some(socket);
        tcp6 = TcpListener::bind(("::1", port)).await.ok();
    }

    let (initial_hosts, hosts_error) = load_hosts(&config.hosts_path);
    let hosts = Arc::new(RwLock::new(initial_hosts));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .no_proxy()
        .build()
        .ok();
    set_status(&status, |s| {
        s.running = true;
        s.bound = bound.clone();
        s.error = None;
        s.doh = config.doh_url.is_some();
        s.hosts_error = hosts_error.clone();
    });

    let config = Arc::new(config);

    // Hosts reload: cheap file read every 2 s; keeps UI edits live without
    // restarting the resolver.
    {
        let hosts = hosts.clone();
        let config = config.clone();
        let status = status.clone();
        let mut stop = stop.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                }
                let (fresh, err) = load_hosts(&config.hosts_path);
                if let Ok(mut slot) = hosts.write() {
                    *slot = fresh;
                }
                set_status(&status, |s| s.hosts_error = err);
            }
        });
    }

    let udp4 = Arc::new(udp4);
    spawn_udp(
        udp4,
        config.clone(),
        hosts.clone(),
        client.clone(),
        stop.clone(),
    );
    if let Some(socket) = udp6 {
        spawn_udp(
            Arc::new(socket),
            config.clone(),
            hosts.clone(),
            client.clone(),
            stop.clone(),
        );
    }
    if let Some(listener) = tcp4 {
        spawn_tcp(
            listener,
            config.clone(),
            hosts.clone(),
            client.clone(),
            stop.clone(),
        );
    }
    if let Some(listener) = tcp6 {
        spawn_tcp(
            listener,
            config.clone(),
            hosts.clone(),
            client.clone(),
            stop.clone(),
        );
    }
    let _ = stop.changed().await;
}

fn spawn_udp(
    socket: Arc<UdpSocket>,
    config: Arc<ResolverConfig>,
    hosts: Arc<RwLock<Hosts>>,
    client: Option<reqwest::Client>,
    mut stop: watch::Receiver<()>,
) {
    tokio::spawn(async move {
        let mut buf = vec![0u8; 65535];
        loop {
            let received = tokio::select! {
                _ = stop.changed() => break,
                received = socket.recv_from(&mut buf) => received,
            };
            let (n, peer) = match received {
                Ok(value) => value,
                // Windows reports WSAECONNRESET on a UDP socket after an ICMP
                // port-unreachable from an earlier reply (the client closed
                // before we answered). It is not fatal: keep serving.
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                Err(_) => break,
            };
            let packet = buf[..n].to_vec();
            let socket = socket.clone();
            let config = config.clone();
            let hosts = hosts.clone();
            let client = client.clone();
            tokio::spawn(async move {
                let snapshot = hosts.read().map(|h| h.clone()).unwrap_or_default();
                if let Some(reply) = handle_message(&packet, &config, &snapshot, &client).await {
                    let _ = socket.send_to(&reply, peer).await;
                }
            });
        }
    });
}

fn spawn_tcp(
    listener: TcpListener,
    config: Arc<ResolverConfig>,
    hosts: Arc<RwLock<Hosts>>,
    client: Option<reqwest::Client>,
    mut stop: watch::Receiver<()>,
) {
    tokio::spawn(async move {
        loop {
            let stream = tokio::select! {
                _ = stop.changed() => break,
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => stream,
                    Err(_) => break,
                },
            };
            let config = config.clone();
            let hosts = hosts.clone();
            let client = client.clone();
            tokio::spawn(async move {
                let _ = serve_tcp(stream, &config, &hosts, &client).await;
            });
        }
    });
}

async fn serve_tcp(
    mut stream: TcpStream,
    config: &ResolverConfig,
    hosts: &Arc<RwLock<Hosts>>,
    client: &Option<reqwest::Client>,
) -> std::io::Result<()> {
    let mut len_buf = [0u8; 2];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut len_buf))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "tcp read"))??;
    let len = u16::from_be_bytes(len_buf) as usize;
    if len == 0 || len > 65535 {
        return Ok(());
    }
    let mut packet = vec![0u8; len];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut packet))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "tcp read"))??;
    let snapshot = hosts.read().map(|h| h.clone()).unwrap_or_default();
    let reply = handle_message(&packet, config, &snapshot, client)
        .await
        .unwrap_or_default();
    if !reply.is_empty() {
        let mut framed = Vec::with_capacity(reply.len() + 2);
        framed.extend_from_slice(&(reply.len() as u16).to_be_bytes());
        framed.extend_from_slice(&reply);
        let _ = tokio::time::timeout(Duration::from_secs(5), stream.write_all(&framed)).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(name: &str, qtype: u16) -> Vec<u8> {
        let mut out = vec![0u8; 12];
        out[0] = 0x12;
        out[1] = 0x34;
        out[2] = 0x01;
        out[3] = 0x00; // RD
        out[5] = 1; // QDCOUNT
        for label in name.split('.') {
            out.push(label.len() as u8);
            out.extend_from_slice(label.as_bytes());
        }
        out.push(0);
        out.extend_from_slice(&qtype.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out
    }

    fn answer_count(reply: &[u8]) -> usize {
        u16::from_be_bytes([reply[6], reply[7]]) as usize
    }

    #[test]
    fn parses_and_validates_hosts() {
        let hosts =
            parse_hosts("# comment\n1.2.3.4 example.com www.example.com\n::1 ipv6.example\n")
                .unwrap();
        assert_eq!(hosts.v4["example.com"], vec![Ipv4Addr::new(1, 2, 3, 4)]);
        assert_eq!(hosts.v6["ipv6.example"], vec![Ipv6Addr::LOCALHOST]);
        assert!(hosts.contains("www.example.com"));
        assert!(parse_hosts("not-an-ip example.com").is_err());
        assert!(parse_hosts("1.2.3.4").is_err());
        assert!(parse_hosts("1.2.3.4 bad@host").is_err());
    }

    #[test]
    fn parses_question_and_answers_from_hosts() {
        let packet = query("example.com", 1);
        let q = parse_question(&packet).unwrap();
        assert_eq!(q.qname, "example.com");
        assert_eq!(q.qtype, 1);
        assert_eq!(q.id, 0x1234);

        let hosts = parse_hosts("1.2.3.4 example.com\n2001:db8::1 v6.example\n").unwrap();
        let cfg = ResolverConfig {
            doh_url: None,
            upstream: "127.0.0.1:9".parse().unwrap(),
            block_aaaa: false,
            hosts_path: PathBuf::new(),
            port: 15353,
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let reply = rt
            .block_on(handle_message(&packet, &cfg, &hosts, &None))
            .unwrap();
        assert_eq!(answer_count(&reply), 1);
        assert_eq!(&reply[reply.len() - 4..], &[1, 2, 3, 4]);
        assert_eq!([reply[0], reply[1]], [0x12, 0x34]);

        let v6 = query("v6.example", 28);
        let reply = rt
            .block_on(handle_message(&v6, &cfg, &hosts, &None))
            .unwrap();
        assert_eq!(answer_count(&reply), 1);
    }

    #[test]
    fn blocks_aaaa_and_keeps_empty_hosts_families_local() {
        let hosts = parse_hosts("1.2.3.4 example.com\n").unwrap();
        let cfg = ResolverConfig {
            doh_url: Some("https://invalid.example/dns-query".into()),
            upstream: "127.0.0.1:9".parse().unwrap(),
            block_aaaa: true,
            hosts_path: PathBuf::new(),
            port: 15353,
        };
        let rt = tokio::runtime::Runtime::new().unwrap();

        let aaaa = query("example.com", 28);
        let reply = rt
            .block_on(handle_message(&aaaa, &cfg, &hosts, &None))
            .unwrap();
        assert_eq!(answer_count(&reply), 0);
        assert_eq!(reply[3] & 0x0F, 0); // NOERROR

        let other_aaaa = query("other.example", 28);
        let reply = rt
            .block_on(handle_message(&other_aaaa, &cfg, &hosts, &None))
            .unwrap();
        assert_eq!(answer_count(&reply), 0);
    }

    #[tokio::test]
    #[ignore = "binds 127.0.0.1:15353; run manually"]
    async fn live_udp_serve_hosts_and_aaaa() {
        let dir = std::env::temp_dir().join(format!("manka-dns-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hosts_path = dir.join("hosts.txt");
        std::fs::write(&hosts_path, "1.2.3.4 host.test\n").unwrap();
        let cfg = ResolverConfig {
            doh_url: None,
            upstream: "127.0.0.1:9".parse().unwrap(),
            block_aaaa: true,
            hosts_path,
            port: 15353,
        };
        let status = Arc::new(Mutex::new(ResolverStatus::default()));
        let (stop, stop_rx) = watch::channel(());
        let handle = tokio::spawn(serve(cfg, status.clone(), stop_rx));
        for _ in 0..40 {
            if status.lock().unwrap().running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(status.lock().unwrap().running, "resolver did not bind");

        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let target: SocketAddr = "127.0.0.1:15353".parse().unwrap();
        client
            .send_to(&query("host.test", 1), target)
            .await
            .unwrap();
        let mut buf = [0u8; 512];
        let n = tokio::time::timeout(Duration::from_secs(2), client.recv(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(answer_count(&buf[..n]), 1);
        assert_eq!(&buf[n - 4..n], &[1, 2, 3, 4]);

        client
            .send_to(&query("other.test", 28), target)
            .await
            .unwrap();
        let n = tokio::time::timeout(Duration::from_secs(2), client.recv(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(answer_count(&buf[..n]), 0);

        drop(stop);
        let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
