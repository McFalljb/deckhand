//! One request per socket. Parse before dispatch so even syntax errors get the security headers,
//! and so an upgrade hands off exactly the bytes already read beyond the blank line.

use std::{borrow::Cow, io, net::Ipv6Addr, sync::Arc, time::Duration};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use deckhand_protocol::{image::ImageRoute, text::Secret};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::{OwnedSemaphorePermit, Semaphore},
    time::{Instant, timeout, timeout_at},
};
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

use super::{Bridge, api::Action, assets, relay};

const HEADER_MAX: usize = 8192;
const BODY_MAX: usize = 4096;
pub(super) const WAIT: Duration = Duration::from_secs(10);
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; font-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'; connect-src 'self'";

pub(super) struct Reply {
    pub status: u16,
    mime: &'static str,
    pub body: Cow<'static, [u8]>,
    pub cache: &'static str,
    pub extra: String,
}

impl Reply {
    pub fn new(status: u16, mime: &'static str, body: impl Into<Cow<'static, [u8]>>) -> Self {
        Self { status, mime, body: body.into(), cache: "no-store", extra: String::new() }
    }
    pub fn status(status: u16) -> Self {
        Self::new(status, "text/plain; charset=utf-8", Vec::new())
    }
    async fn send(&self, socket: &mut TcpStream, host: &str) -> io::Result<()> {
        let status = hyper::StatusCode::from_u16(self.status).expect("our own HTTP status");
        let ws = if host.is_empty() { String::new() } else { format!(" ws://{host} wss://{host}") };
        let mut head = format!(
            "HTTP/1.1 {status}\r\nContent-Security-Policy: {CSP}{ws}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nCache-Control: {}\r\n{}",
            self.cache, self.extra
        );
        if self.status != 101 {
            head.push_str("Connection: close\r\n");
            if self.status != 304 {
                head.push_str(&format!("Content-Type: {}\r\nContent-Length: {}\r\n", self.mime, self.body.len()));
            }
        }
        head.push_str("\r\n");
        socket.write_all(head.as_bytes()).await?;
        socket.write_all(&self.body).await
    }
}

fn safe_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 255 {
        return false;
    }
    let (name, port) = if host.starts_with('[') {
        let Some((addr, rest)) = host.split_once(']') else { return false };
        if addr[1..].parse::<Ipv6Addr>().is_err() {
            return false;
        }
        if rest.is_empty() {
            return true;
        }
        let Some(port) = rest.strip_prefix(':') else { return false };
        ("ipv6", Some(port))
    } else {
        host.split_once(':').map_or((host, None), |(h, p)| (h, Some(p)))
    };
    name.trim_end_matches('.')
        .split('.')
        .all(|part| !part.is_empty() && part.len() <= 63 && !part.starts_with('-') && !part.ends_with('-') && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        && port.is_none_or(|p| p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|n| n > 0))
}

struct Request {
    host: String,
    target: String,
    post: bool,
    cookie: Secret,
    key: Secret,
    upgrade: Option<String>,
    etag: String,
    encoding: String,
    length: usize,
    body: Vec<u8>,
}

impl Request {
    fn parse(head: &[u8]) -> Result<Self, u16> {
        if head.len() > HEADER_MAX {
            return Err(431);
        }
        if head.starts_with(b"\r\n") || head.split_inclusive(|b| *b == b'\n').any(|line| !line.ends_with(b"\r\n")) {
            return Err(400);
        }
        let mut headers = [httparse::EMPTY_HEADER; 128];
        let mut request = httparse::Request::new(&mut headers);
        if request.parse(head).map_err(|_| 400u16)? != httparse::Status::Complete(head.len()) {
            return Err(400);
        }
        let post = match request.method {
            Some("GET") => false,
            Some("POST") => true,
            Some(method) if method.len() <= 16 && method.bytes().all(|b| b.is_ascii_uppercase()) => return Err(405),
            _ => return Err(400),
        };
        let target = request.path.ok_or(400u16)?;
        if !target.starts_with('/') || target.starts_with("//") || target.contains(['#', '\\']) || target.len() > 2048 || !target.is_ascii() {
            return Err(400);
        }
        let one = |name: &str| {
            let mut matched = request.headers.iter().filter(|h| h.name.eq_ignore_ascii_case(name));
            let Some(first) = matched.next() else { return Ok(None) };
            if matched.next().is_some() {
                return Err(400u16);
            }
            std::str::from_utf8(first.value).map(Some).map_err(|_| 400u16)
        };
        let host = one("host")?.filter(|host| safe_host(host)).ok_or(400u16)?;
        let path = target.split('?').next().unwrap();
        let origin = one("origin")?;
        if one("transfer-encoding")?.is_some() {
            return Err(400);
        }
        let length = match one("content-length")? {
            Some(s) if s.len() <= 9 && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().map_err(|_| 400u16)?,
            Some(_) => return Err(400),
            None if post => return Err(411),
            None => 0,
        };
        if !post && length != 0 {
            return Err(400);
        }
        if length > BODY_MAX {
            return Err(413);
        }
        let key = Secret::new(one("x-deckhand-key")?.unwrap_or_default());
        let mut cookies = one("cookie")?.unwrap_or_default().split(';').filter_map(|s| s.trim().strip_prefix("deckhand_web="));
        let cookie = Secret::new(cookies.next().unwrap_or_default());
        if cookies.next().is_some() {
            return Err(400);
        }
        let upgrade = one("upgrade")?;
        if (post || path == "/ws" || upgrade.is_some() || origin.is_some())
            && !origin.and_then(|o| o.strip_prefix("http://").or_else(|| o.strip_prefix("https://"))).is_some_and(|o| o.eq_ignore_ascii_case(host))
        {
            return Err(403);
        }
        if path == ImageRoute::PATH && one("sec-fetch-site")?.is_some_and(|s| s != "same-origin" && s != "none") {
            return Err(403);
        }
        let upgrade = if path == "/ws" {
            let has = |value: Option<&str>, token: &str| value.is_some_and(|v| v.split(',').any(|s| s.trim().eq_ignore_ascii_case(token)));
            let challenge = one("sec-websocket-key")?.ok_or(400u16)?;
            if post
                || request.version != Some(1)
                || !has(upgrade, "websocket")
                || !has(one("connection")?, "upgrade")
                || one("sec-websocket-version")? != Some("13")
                || !BASE64_STANDARD.decode(challenge).is_ok_and(|b| b.len() == 16)
            {
                return Err(400);
            }
            Some(derive_accept_key(challenge.as_bytes()))
        } else {
            None
        };
        Ok(Self {
            host: host.into(),
            target: target.into(),
            post,
            cookie,
            key,
            upgrade,
            etag: one("if-none-match")?.unwrap_or_default().into(),
            encoding: one("accept-encoding")?.unwrap_or_default().into(),
            length,
            body: Vec::new(),
        })
    }

    async fn read(socket: &mut TcpStream) -> Result<Self, u16> {
        let mut bytes = vec![0; HEADER_MAX];
        let mut used: usize = 0;
        let end = loop {
            if used == HEADER_MAX {
                return Err(431);
            }
            let start = used.saturating_sub(3);
            let got = socket.read(&mut bytes[used..]).await.map_err(|_| 400u16)?;
            if got == 0 {
                return Err(400);
            }
            used += got;
            if let Some(pos) = bytes[start..used].windows(4).position(|w| w == b"\r\n\r\n") {
                break start + pos + 4;
            }
        };
        let mut req = Self::parse(&bytes[..end])?;
        if req.upgrade.is_some() {
            req.body = bytes[end..used].to_vec();
        } else {
            let have = (used - end).min(req.length);
            req.body = bytes[end..end + have].to_vec();
            req.body.resize(req.length, 0);
            socket.read_exact(&mut req.body[have..]).await.map_err(|_| 400u16)?;
        }
        Ok(req)
    }

    async fn answer(&self, bridge: &Bridge) -> Reply {
        let path = self.target.split('?').next().unwrap();
        let action = match (self.post, path) {
            (false, "/ws") => Action::Upgrade,
            (false, "/api/whoami") => Action::Who,
            (true, "/api/pair") => {
                let body = json_body(&self.body);
                Action::Pair { code: Secret::new(body["code"].as_str().unwrap_or_default()), name: body["name"].as_str().unwrap_or_default().into() }
            }
            (true, "/api/unpair") => Action::Unpair(self.key.clone()),
            (false, ImageRoute::PATH) => match ImageRoute::read(&self.target) {
                Some(route) => Action::Image(route),
                None => return Reply::status(400),
            },
            (false, "/api/push/config") | (true, "/api/push/subscribe" | "/api/push/unsubscribe" | "/api/push/test") => {
                Action::Push { key: self.key.clone(), path: path.into(), body: json_body(&self.body) }
            }
            (_, "/api/pair" | "/api/whoami" | "/api/unpair" | "/api/push/subscribe" | "/api/push/unsubscribe" | "/api/push/test" | ImageRoute::PATH) | (true, _) => return Reply::status(405),
            _ => return assets::get(path, &self.etag, &self.encoding).unwrap_or_else(|| Reply::status(404)),
        };
        bridge.ask(self.cookie.clone(), action).await
    }
}
fn json_body(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).unwrap_or_default()
}

async fn finish(mut socket: TcpStream) {
    let _ = socket.shutdown().await;
    let mut junk = [0u8; 1024];
    let _ = timeout(Duration::from_millis(50), async {
        let mut drained = 0usize;
        while drained < BODY_MAX {
            match socket.read(&mut junk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => drained += n,
            }
        }
    })
    .await;
}

pub(super) async fn serve(mut socket: TcpStream, deadline: Instant, bridge: Bridge, http: OwnedSemaphorePermit, relays: Arc<Semaphore>) {
    let req = match timeout_at(deadline, Request::read(&mut socket)).await.unwrap_or(Err(408)) {
        Ok(req) => req,
        Err(code) => {
            let _ = timeout(WAIT, Reply::status(code).send(&mut socket, "")).await;
            finish(socket).await;
            return;
        }
    };
    let mut reply = req.answer(&bridge).await;
    if let Some(accept) = req.upgrade
        && reply.status == 200
    {
        if let Ok(slot) = relays.try_acquire_owned() {
            drop(http);
            reply.status = 101;
            reply.extra = format!("Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {accept}\r\n");
            if matches!(timeout(WAIT, reply.send(&mut socket, &req.host)).await, Ok(Ok(()))) {
                relay::run(socket, req.body, bridge, req.cookie).await;
            }
            drop(slot);
            return;
        }
        reply = Reply::status(503);
    }
    let _ = timeout(WAIT, reply.send(&mut socket, &req.host)).await;
    finish(socket).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_edge_guard_limits_and_ambiguous_headers() {
        let prefix = "POST /api/pair HTTP/1.1\r\nHost: [::1]:7433\r\nOrigin: https://[::1]:7433\r\nContent-Length: 4096\r\nX-Pad: ";
        let mut head = format!("{prefix}{}\r\n\r\n", "a".repeat(HEADER_MAX - prefix.len() - 4));
        assert_eq!(Request::parse(head.as_bytes()).unwrap().length, BODY_MAX);
        head.insert(prefix.len(), 'a');
        assert_eq!(Request::parse(head.as_bytes()).err(), Some(431));
        for (method, headers, status) in [
            ("GET /", "Host: x;bad\r\n", 400),
            ("GET /", "Host: localhost:99999\r\n", 400),
            ("GET /", "Host: x\r\nOrigin: http://x\r\nORIGIN: http://x\r\n", 400),
            ("GET /", "Host: x\r\nContent-Length: 0\r\nContent-Length: 0\r\n", 400),
            ("GET /", "Host: x\r\nContent-Length: 1\r\n", 400),
            ("GET /ws", "Host: x\r\nOrigin: http://x:80\r\n", 403),
            ("POST /", "Host: x\r\n", 411),
            ("POST /", "Host: x\r\nContent-Length: 4097\r\n", 413),
            ("GET http://x/", "Host: x\r\n", 400),
            ("GET //x/", "Host: x\r\n", 400),
            ("GET /", "Host: x\r\n folded\r\n", 400),
            ("DELETE /", "Host: x\r\n", 405),
        ] {
            assert_eq!(Request::parse(format!("{method} HTTP/1.1\r\n{headers}\r\n").as_bytes()).err(), Some(status), "{method} {headers}");
        }
    }
}
