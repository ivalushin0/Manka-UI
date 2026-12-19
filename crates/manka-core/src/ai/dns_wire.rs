use super::*;

// ---------------------------------------------------------------------------
// DNS wire helpers and probes

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsWireAnswer {
    pub rcode: u8,
    pub addresses: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DnsAnswer {
    pub rcode: u8,
    pub addresses: Vec<String>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ProbeReply {
    pub ok: bool,
    pub ttfb_ms: u64,
    pub exit_country: String,
    pub error: String,
}

pub fn build_dns_query(domain: &str, id: u16) -> Result<Vec<u8>, String> {
    let domain =
        clean_domain(domain).ok_or_else(|| "некорректный домен DNS-запроса".to_string())?;
    let mut out = Vec::with_capacity(32 + domain.len());
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x00]); // RD
    out.extend_from_slice(&[0x00, 0x01]); // QDCOUNT=1
    out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    for label in domain.split('.') {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]); // A IN
    Ok(out)
}

pub fn read_u16(data: &[u8], at: usize) -> Result<u16, String> {
    data.get(at..at + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .ok_or_else(|| "короткий DNS-ответ".to_string())
}

pub fn skip_dns_name(data: &[u8], start: usize) -> Result<usize, String> {
    let mut p = start;
    let mut guard = 0;
    while p < data.len() && guard < 128 {
        guard += 1;
        let len = data[p] as usize;
        if len == 0 {
            return Ok(p + 1);
        }
        if len & 0xC0 == 0xC0 {
            if p + 1 >= data.len() {
                return Err("плохой указатель DNS-имени".into());
            }
            return Ok(p + 2);
        }
        if len & 0xC0 != 0 || p + 1 + len > data.len() {
            return Err("плохое DNS-имя".into());
        }
        p += 1 + len;
    }
    Err("слишком длинное DNS-имя".into())
}

pub fn parse_dns_response(data: &[u8], expected_id: Option<u16>) -> Result<DnsWireAnswer, String> {
    if data.len() < 12 {
        return Err("короткий DNS-ответ".into());
    }
    if data.len() > 65536 {
        return Err("слишком большой DNS-ответ".into());
    }
    let id = u16::from_be_bytes([data[0], data[1]]);
    if let Some(expected) = expected_id {
        if id != expected {
            return Err("DNS id mismatch".into());
        }
    }
    let flags = u16::from_be_bytes([data[2], data[3]]);
    if flags & 0x8000 == 0 {
        return Err("not a response".into());
    }
    let rcode = (flags & 0x000F) as u8;
    let qd = read_u16(data, 4)? as usize;
    let an = read_u16(data, 6)? as usize;
    let mut p = 12usize;
    for _ in 0..qd {
        p = skip_dns_name(data, p)?;
        if p + 4 > data.len() {
            return Err("truncated question".into());
        }
        p += 4;
    }
    let mut addresses = Vec::new();
    for _ in 0..an {
        p = skip_dns_name(data, p)?;
        if p + 10 > data.len() {
            return Err("truncated answer".into());
        }
        let rtype = read_u16(data, p)?;
        let class = read_u16(data, p + 2)?;
        let rdlen = read_u16(data, p + 8)? as usize;
        p += 10;
        if p + rdlen > data.len() {
            return Err("truncated rdata".into());
        }
        if rtype == 1 && class == 1 && rdlen == 4 {
            addresses.push(format!(
                "{}.{}.{}.{}",
                data[p],
                data[p + 1],
                data[p + 2],
                data[p + 3]
            ));
        }
        p += rdlen;
    }
    Ok(DnsWireAnswer { rcode, addresses })
}

pub fn is_proxy_answer(answers: &[String], baseline: &[String]) -> bool {
    if answers.is_empty() || baseline.is_empty() {
        return false;
    }
    if answers.iter().any(|a| a == "0.0.0.0" || a == "::") {
        return false;
    }
    let base: HashSet<&str> = baseline.iter().map(String::as_str).collect();
    answers.iter().any(|a| !base.contains(a.as_str()))
}

pub async fn read_doh_body(resp: reqwest::Response) -> Result<Vec<u8>, String> {
    if resp.content_length().is_some_and(|n| n > 65536) {
        return Err("DoH ответ слишком большой".into());
    }
    let mut out = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("DoH body: {e}"))?;
        if out.len() + bytes.len() > 65536 {
            return Err("DoH ответ слишком большой".into());
        }
        out.extend_from_slice(&bytes);
    }
    Ok(out)
}

pub async fn doh_query(url: &str, domain: &str, timeout_ms: u64) -> Result<DnsAnswer, String> {
    if !valid_doh_url(url) {
        return Err("некорректный DoH URL".into());
    }
    let started = Instant::now();
    let id: u16 = rand::random::<u16>().max(1);
    let query = build_dns_query(domain, id)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .connect_timeout(Duration::from_millis(timeout_ms))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| format!("DoH client: {e}"))?;
    let resp = client
        .post(url.trim())
        .header(reqwest::header::CONTENT_TYPE, "application/dns-message")
        .header(reqwest::header::ACCEPT, "application/dns-message")
        .header(reqwest::header::USER_AGENT, "Manka")
        .body(query)
        .send()
        .await
        .map_err(|e| format!("DoH не ответил: {}", compact_net_error(&e)))?;
    let status = resp.status();
    if status.as_u16() != 200 {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    let bytes = read_doh_body(resp).await?;
    let parsed = parse_dns_response(&bytes, Some(id)).map_err(|e| format!("DoH: {e}"))?;
    Ok(DnsAnswer {
        rcode: parsed.rcode,
        addresses: parsed.addresses,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

pub fn compact_net_error(e: &(dyn std::error::Error + 'static)) -> String {
    let mut cur: &(dyn std::error::Error + 'static) = e;
    let mut text = cur.to_string();
    while let Some(src) = cur.source() {
        cur = src;
        let s = cur.to_string();
        if s.len() <= 120 {
            text = s;
        }
    }
    text.chars().take(140).collect()
}

pub async fn udp_query(endpoint: &str, domain: &str, timeout_ms: u64) -> Result<DnsAnswer, String> {
    if !valid_udp_endpoint(endpoint) {
        return Err("некорректный UDP endpoint".into());
    }
    let addr_text = if endpoint.contains(':') {
        endpoint.trim().to_string()
    } else {
        format!("{}:53", endpoint.trim())
    };
    let target: SocketAddr = addr_text
        .parse()
        .map_err(|_| "некорректный UDP endpoint".to_string())?;
    let started = Instant::now();
    let id: u16 = rand::random::<u16>().max(1);
    let query = build_dns_query(domain, id)?;
    let socket = tokio::net::UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| format!("UDP socket: {e}"))?;
    socket
        .connect(target)
        .await
        .map_err(|e| format!("UDP connect: {e}"))?;
    socket
        .send(&query)
        .await
        .map_err(|e| format!("UDP send: {e}"))?;
    let mut buf = [0u8; 4096];
    let n = tokio::time::timeout(Duration::from_millis(timeout_ms), socket.recv(&mut buf))
        .await
        .map_err(|_| "UDP timeout".to_string())?
        .map_err(|e| format!("UDP recv: {e}"))?;
    let parsed = parse_dns_response(&buf[..n], Some(id)).map_err(|e| format!("UDP: {e}"))?;
    Ok(DnsAnswer {
        rcode: parsed.rcode,
        addresses: parsed.addresses,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Ordinary (non-Smart-DNS) answer used as the "did DNS actually change?"
/// baseline. While Smart DNS is enabled, Windows NRPT redirects the selected AI
/// domains even for the process's own `lookup_host`, so using the system
/// resolver would compare a provider against the *currently active* proxy
/// answer and make rechecks reject the working provider. Query public DoH by IP
/// instead: that path bypasses NRPT and has no dependency on the active rules.
pub async fn baseline_query(domain: &str, timeout_ms: u64) -> Option<Vec<String>> {
    let domain = clean_domain(domain)?;
    let queries = AI_DEFAULT_UPSTREAMS
        .iter()
        .map(|url| doh_query(url, domain.as_str(), timeout_ms));
    let answers = futures_util::future::join_all(queries).await;
    for answer in answers.into_iter().flatten() {
        if answer.rcode == 0 && !answer.addresses.is_empty() {
            let mut out: Vec<String> = Vec::new();
            for addr in answer.addresses {
                if !out.contains(&addr) {
                    out.push(addr);
                }
            }
            return Some(out);
        }
    }
    None
}

/// Probe a local resolver on a UDP port (used to verify Aidns actually answers).
pub async fn loopback_query(
    addr: SocketAddr,
    domain: &str,
    timeout_ms: u64,
) -> Result<DnsAnswer, String> {
    let started = Instant::now();
    let id: u16 = rand::random::<u16>().max(1);
    let query = build_dns_query(domain, id)?;
    let bind = if addr.ip().is_ipv4() {
        "127.0.0.1:0"
    } else {
        "[::1]:0"
    };
    let socket = tokio::net::UdpSocket::bind(bind)
        .await
        .map_err(|e| format!("UDP socket: {e}"))?;
    socket
        .send_to(&query, addr)
        .await
        .map_err(|e| format!("UDP send: {e}"))?;
    let mut buf = [0u8; 4096];
    let (n, _) = tokio::time::timeout(
        Duration::from_millis(timeout_ms),
        socket.recv_from(&mut buf),
    )
    .await
    .map_err(|_| "UDP timeout".to_string())?
    .map_err(|e| format!("UDP recv: {e}"))?;
    let parsed = parse_dns_response(&buf[..n], Some(id)).map_err(|e| format!("UDP: {e}"))?;
    Ok(DnsAnswer {
        rcode: parsed.rcode,
        addresses: parsed.addresses,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}
