#![allow(clippy::all)]
use crate::R;
pub type Part = (&'static str, fn(&[String]) -> R<String>);
pub static PARTS: &[Part] = &[
    #[cfg(feature = "json")] ("json", json),
    #[cfg(feature = "os")] ("os", os),
    #[cfg(feature = "sqlite")] ("sqlite", sqlite),
    #[cfg(feature = "zstd")] ("zstd", zst),
    #[cfg(feature = "syntax")] ("syntax", syntax::run),
    #[cfg(feature = "ghostty")] ("ghostty", ghostty),
    #[cfg(feature = "tokio")] ("tokio", tokio_part),
    #[cfg(feature = "axum")] ("axum", web_edge::run),
    #[cfg(feature = "rustls")] ("rustls", tls::run),
    #[cfg(feature = "quinn")] ("quinn", quic),
    #[cfg(feature = "tcp")] ("tcp", tcp),
    #[cfg(feature = "crypto")] ("crypto", crypto),
    #[cfg(feature = "text")] ("text", text),
    #[cfg(feature = "quickjs")] ("quickjs", js::run),
    #[cfg(feature = "proc")] ("proc", proc_part),
];
#[allow(dead_code)]
fn arg(a: &[String], i: usize, or: &str) -> String { a.get(i).cloned().unwrap_or_else(|| std::env::var("U1_X").unwrap_or(or.into())) }

#[cfg(feature = "json")]
mod protocol { include!(concat!(env!("OUT_DIR"), "/protocol.rs")); }
#[cfg(feature = "json")]
fn json(a: &[String]) -> R<String> {
    let text = arg(a, 0, r#"{"cmd":"result.0","ok":true,"item":{"name":"x","at":{"id":3},"size":4},"mode":"ask"}"#);
    let c: protocol::Command = serde_json::from_str(&text)?;
    let v = serde_json::to_value(&c)?;
    let back: protocol::Command = serde_json::from_value(v.clone())?;
    assert!(back == c);
    Ok(format!("{} {:?}", serde_json::to_string_pretty(&v)?.len(), c))
}

#[cfg(feature = "os")]
fn os(a: &[String]) -> R<String> {
    use rustix::{event::{PollFd, PollFlags, poll}, fs::{Mode, OFlags}, net, pty, termios};
    let m = pty::openpt(pty::OpenptFlags::RDWR | pty::OpenptFlags::NOCTTY)?;
    pty::grantpt(&m)?;
    pty::unlockpt(&m)?;
    let name = pty::ptsname(&m, Vec::new())?;
    let s = rustix::fs::open(name.as_c_str(), OFlags::RDWR | OFlags::NOCTTY, Mode::empty())?;
    termios::tcsetwinsize(&s, termios::Winsize { ws_row: 24, ws_col: 80, ws_xpixel: 0, ws_ypixel: 0 })?;
    let (x, y) = net::socketpair(net::AddressFamily::UNIX, net::SocketType::STREAM, net::SocketFlags::empty(), None)?;
    let fds = [std::os::fd::AsFd::as_fd(&s)];
    let mut space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut anc = net::SendAncillaryBuffer::new(&mut space);
    anc.push(net::SendAncillaryMessage::ScmRights(&fds));
    net::sendmsg(&x, &[std::io::IoSlice::new(arg(a, 0, "hi").as_bytes())], &mut anc, net::SendFlags::empty())?;
    let mut p = [PollFd::new(&y, PollFlags::IN)];
    poll(&mut p, None)?;
    let mut buf = [0u8; 64];
    let mut space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut anc = net::RecvAncillaryBuffer::new(&mut space);
    let got = net::recvmsg(&y, &mut [std::io::IoSliceMut::new(&mut buf)], &mut anc, net::RecvFlags::empty())?;
    let n = anc.drain().count();
    // SAFETY: getppid has no preconditions
    let parent = unsafe { libc::getppid() };
    Ok(format!("{} bytes, {n} message, {:?}, parent {}", got.bytes, termios::tcgetwinsize(&m)?, parent > 0))
}

#[cfg(feature = "proc")]
fn proc_part(a: &[String]) -> R<String> {
    use process_wrap::std::*;
    let mut c = CommandWrap::with_new(arg(a, 0, "/usr/bin/true"), |c| { c.stdout(std::process::Stdio::piped()); });
    c.wrap(ProcessGroup::leader()).wrap(KillOnDrop);
    let s = c.spawn()?.wait()?;
    #[cfg(target_os = "macos")]
    {
        use security_framework::os::macos::code_signing::{Flags, SecCode, SecRequirement};
        let req: SecRequirement = arg(a, 1, "anchor apple").parse()?;
        let me = SecCode::for_self(Flags::NONE)?;
        return Ok(format!("{s} {:?}", me.check_validity(Flags::NONE, &req).is_ok()));
    }
    #[allow(unreachable_code)]
    Ok(format!("{s}"))
}

#[cfg(feature = "sqlite")]
fn sqlite(a: &[String]) -> R<String> {
    use rusqlite::{Connection, backup::Backup, config::DbConfig, hooks::{AuthAction, AuthContext, Authorization}, params};
    let c = Connection::open(arg(a, 0, ":memory:"))?;
    c.pragma_update(None, "foreign_keys", true)?;
    c.execute_batch("CREATE VIRTUAL TABLE t USING fts5(body, tokenize='porter unicode61'); CREATE TABLE s(id INTEGER PRIMARY KEY, v TEXT);")?;
    c.execute("INSERT INTO t VALUES (?1)", params![arg(a, 1, "the quick brown foxes")])?;
    let hit: String = c.query_row("SELECT snippet(t,0,'[',']','…',8) FROM t WHERE t MATCH ?1 ORDER BY rank", params![arg(a, 2, "fox")], |r| r.get(0))?;
    let mut d = Connection::open_in_memory()?;
    Backup::new(&c, &mut d)?.run_to_completion(10, std::time::Duration::ZERO, None)?;
    d.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    d.pragma_update(None, "trusted_schema", false)?;
    d.authorizer(Some(|x: AuthContext<'_>| match x.action { AuthAction::Delete { .. } => Authorization::Deny, _ => Authorization::Allow }))?;
    let denied = d.execute("DELETE FROM s", []).is_err();
    let mut q = d.prepare("PRAGMA compile_options")?;
    let opts: Vec<String> = q.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for o in ["OMIT_LOAD_EXTENSION", "DQS=0", "OMIT_DEPRECATED", "OMIT_SHARED_CACHE", "LIKE_DOESNT_MATCH_BLOBS", "ENABLE_FTS5"] {
        if !opts.iter().any(|x| x == o) { return Err(format!("SQLite built without {o}").into()); }
    }
    Ok(format!("{hit}, delete denied {denied}, {} options", opts.len()))
}

#[cfg(feature = "zstd")]
fn zst(a: &[String]) -> R<String> {
    use std::io::{Read, Write};
    let mut e = zstd::stream::Encoder::new(Vec::new(), arg(a, 1, "3").parse()?)?;
    e.write_all(arg(a, 0, "hello hello hello").as_bytes())?;
    let z = e.finish()?;
    let mut d = zstd::stream::Decoder::new(&z[..])?;
    d.window_log_max(27)?;
    let mut s = String::new();
    d.take(1 << 20).read_to_string(&mut s)?;
    Ok(format!("{} -> {}", z.len(), s.len()))
}

#[cfg(feature = "syntax")]
mod syntax {
    use super::*;
    use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator};
    // the declarations v1's symbols.odin lists, by node type
    const KINDS: &[(&str, &str)] = &[("function_definition", "fn"), ("function_declaration", "fn"), ("function_item", "fn"), ("procedure_declaration", "fn"), ("method_definition", "method"), ("method_declaration", "method"),
        ("class_declaration", "class"), ("class_definition", "class"), ("class_specifier", "class"), ("class_interface", "class"), ("struct_item", "struct"), ("struct_specifier", "struct"), ("enum_item", "enum"), ("interface_declaration", "iface"),
        ("impl_item", "type"), ("mod_item", "mod"), ("const_item", "const"), ("type_alias_declaration", "type"), ("table", "key"), ("pair", "key"), ("block_mapping_pair", "key"), ("section", "key")];
    fn outline(n: Node, src: &str, depth: usize, out: &mut Vec<String>) {
        if depth > 32 { return }
        if let Some(k) = KINDS.iter().find(|k| k.0 == n.kind()) {
            let name = n.child_by_field_name("name").or_else(|| n.named_child(0)).map(|c| &src[c.byte_range()]).unwrap_or("");
            out.push(format!("{} {name} {}", k.1, n.start_position().row + 1));
        }
        for i in 0..n.named_child_count() as u32 { if let Some(c) = n.named_child(i) { outline(c, src, depth + 1, out) } }
    }
    /// `u1 syntax` parses one line in each language; `u1 syntax LANG FILE N` parses FILE N times
    /// and prints the CPU time of the parses alone.
    pub fn run(a: &[String]) -> R<String> {
        let (mut caps, mut syms, mut n) = (0, Vec::new(), 0);
        for l in grammars::LANGS {
            if a.first().is_some_and(|x| x != l.name) { continue }
            let src = match a.get(1) { Some(f) => std::fs::read_to_string(f)?, None => l.line.to_owned() };
            let lang = Language::new(l.f);
            let mut p = Parser::new();
            p.set_language(&lang)?;
            let mut tree = p.parse(&src, None).ok_or("no tree")?;
            if let Some(k) = a.get(2) {
                let k: u32 = k.parse()?;
                let t = cpu();
                for _ in 0..k { tree = p.parse(&src, None).ok_or("no tree")?; }
                println!("parse_ms {:.3}", (cpu() - t) * 1000.0 / k as f64);
            }
            let q = Query::new(&lang, &l.queries.concat()).map_err(|e| format!("{}: {e}", l.name))?;
            let mut c = QueryCursor::new();
            let mut it = c.captures(&q, tree.root_node(), src.as_bytes());
            while let Some((m, i)) = it.next() { caps += q.capture_names()[m.captures()[*i].index as usize].len().min(1) }
            if a.first().is_none() && tree.root_node().has_error() { return Err(format!("{}: parse error", l.name).into()) }
            outline(tree.root_node(), &src, 0, &mut syms);
            n += 1;
        }
        syms.truncate(8);
        Ok(format!("{n} languages, {caps} captures, {syms:?}"))
    }
    fn cpu() -> f64 {
        #[repr(C)] struct Ts { s: i64, ns: i64 }
        unsafe extern "C" { fn clock_gettime(id: i32, t: *mut Ts) -> i32; }
        let mut t = Ts { s: 0, ns: 0 };
        // SAFETY: t is a timespec on 64-bit systems; CLOCK_PROCESS_CPUTIME_ID is 12 on macOS, 2 on Linux
        unsafe { clock_gettime(if cfg!(target_os = "macos") { 12 } else { 2 }, &mut t) };
        t.s as f64 + t.ns as f64 / 1e9
    }
}

#[cfg(feature = "ghostty")]
fn ghostty(a: &[String]) -> R<String> {
    use ghostty_sys::*;
    let e = |e: Error| format!("{e:?}");
    let mut t = Terminal::new(80, 24).map_err(e)?;
    t.set_kitty_image_limit(1 << 20);
    t.write(arg(a, 0, "\x1b[1;31mhello\x1b[0m wörld\r\n\x1b]0;title\x07").as_bytes());
    t.resize(100, 30, 8, 16).map_err(e)?;
    let mut keys = Vec::new();
    KeyEncoder::new().map_err(e)?.encode(&t, OptionAsAlt::default(), &KeyInput::default(), &mut keys).map_err(e)?;
    let mut mouse = Vec::new();
    MouseEncoder::new().map_err(e)?.encode(&t, MouseGeometry { width: 800, height: 480, cell_width: 8, cell_height: 16, padding: 0 }, &MouseInput { action: MouseAction::Press, button: Some(MouseButton::Left), mods: Mods::default(), x: 9.0, y: 9.0, pressed: true }, &mut mouse).map_err(e)?;
    let mut rs = RenderState::new().map_err(e)?;
    rs.update(&mut t).map_err(e)?;
    let mut rows = 0;
    rs.rows(|_| rows += 1);
    let images = rs.images().len();
    let snap = t.snapshot().map_err(e)?;
    let u = Terminal::restore(snap, 1 << 16).map_err(e)?;
    Ok(format!("{} rows {rows} images {images} replay {} paste {} text {}", u.title(), u.vt_replay().map_err(e)?.len(), encode_paste("x", true).len(), String::from_utf8_lossy(&u.plain_text().map_err(e)?).trim()))
}

#[cfg(feature = "tokio")]
fn rt() -> R<tokio::runtime::Runtime> { Ok(tokio::runtime::Builder::new_current_thread().enable_io().enable_time().build()?) }
#[cfg(feature = "tokio")]
fn tokio_part(a: &[String]) -> R<String> {
    use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream, UdpSocket}, time};
    let msg = arg(a, 0, "ping");
    rt()?.block_on(async move {
        let l = TcpListener::bind("127.0.0.1:0").await?;
        let at = l.local_addr()?;
        let u = UdpSocket::bind("127.0.0.1:0").await?;
        u.send_to(msg.as_bytes(), u.local_addr()?).await?;
        let srv = tokio::spawn(async move { let (mut s, _) = l.accept().await?; let mut b = [0; 64]; let n = s.read(&mut b).await?; s.write_all(&b[..n]).await });
        let mut c = TcpStream::connect(at).await?;
        c.write_all(msg.as_bytes()).await?;
        let mut b = [0; 64];
        let n = time::timeout(time::Duration::from_secs(5), c.read(&mut b)).await??;
        srv.await??;
        time::sleep(time::Duration::from_millis(1)).await;
        Ok(format!("{n} bytes back"))
    })
}

#[cfg(feature = "axum")]
mod web_edge {
    use super::*;
    use axum::{Router, extract::ws::{Message, WebSocketUpgrade}, response::IntoResponse, routing::get};
    use futures_util::StreamExt;
    use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}};
    async fn ws(up: WebSocketUpgrade) -> impl IntoResponse {
        up.max_message_size(16 << 20).on_upgrade(|mut s| async move { while let Some(Ok(m)) = s.next().await { if let Message::Binary(b) = m { let _ = s.send(Message::Binary(b)).await; } } })
    }
    pub fn run(a: &[String]) -> R<String> {
        let body = arg(a, 0, "hello");
        rt()?.block_on(async move {
            let app = Router::new().route("/", get(move || async move { ([("x-frame-options", "DENY")], body) })).route("/ws", get(ws));
            let l = TcpListener::bind("127.0.0.1:0").await?;
            let at = l.local_addr()?;
            // §3.5: our own accept loop, hyper's limits set
            tokio::spawn(async move {
                while let Ok((s, _)) = l.accept().await {
                    let svc = hyper_util::service::TowerToHyperService::new(app.clone());
                    tokio::spawn(async move {
                        let mut h = hyper::server::conn::http1::Builder::new();
                        h.max_buf_size(8192).timer(hyper_util::rt::TokioTimer::new()).header_read_timeout(std::time::Duration::from_secs(10)).keep_alive(false);
                        let _ = h.serve_connection(hyper_util::rt::TokioIo::new(s), svc).with_upgrades().await;
                    });
                }
            });
            let mut c = TcpStream::connect(at).await?;
            c.write_all(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n").await?;
            let mut page = String::new();
            c.read_to_string(&mut page).await?;
            let mut c = TcpStream::connect(at).await?;
            c.write_all(b"GET /ws HTTP/1.1\r\nHost: a\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").await?;
            let mut b = [0; 1024];
            let n = c.read(&mut b).await?;
            c.write_all(&[0x82, 0x81, 0, 0, 0, 0, 7]).await?; // a masked binary frame with one byte, 7
            let mut echo = [0; 3];
            c.read_exact(&mut echo).await?;
            if echo != [0x82, 1, 7] { return Err("no echo".into()) }
            Ok(format!("{} / {}", page.lines().next().unwrap_or(""), String::from_utf8_lossy(&b[..n]).lines().next().unwrap_or("")))
        })
    }
}

#[cfg(feature = "rustls")]
mod tls {
    use super::*;
    use rustls::{CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, DistinguishedName, Error, ServerConfig, ServerConnection, SignatureScheme,
        client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier}, crypto::{CryptoProvider, WebPkiSupportedAlgorithms, verify_tls13_signature_with_raw_key},
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime}, server::danger::{ClientCertVerified, ClientCertVerifier}, sign::CertifiedKey};
    use std::sync::Arc;
    #[allow(deprecated)] // since 0.23.48: no post-quantum key exchange
    fn provider() -> CryptoProvider { rustls::crypto::ring::default_provider() }
    /// Both sides pin one Ed25519 raw public key (§3.6).
    #[derive(Debug)]
    struct Pin(Vec<u8>, WebPkiSupportedAlgorithms);
    impl Pin {
        fn check(&self, c: &CertificateDer) -> Result<(), Error> { if c.as_ref() == self.0 { Ok(()) } else { Err(Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure)) } }
        fn sig(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> { verify_tls13_signature_with_raw_key(m, &SubjectPublicKeyInfoDer::from(c.as_ref()), d, &self.1) }
    }
    impl ServerCertVerifier for Pin {
        fn verify_server_cert(&self, c: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, Error> { self.check(c).map(|_| ServerCertVerified::assertion()) }
        fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> { Err(Error::General("TLS 1.3 only".into())) }
        fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> { self.sig(m, c, d) }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { vec![SignatureScheme::ED25519] }
        fn requires_raw_public_keys(&self) -> bool { true }
    }
    impl ClientCertVerifier for Pin {
        fn root_hint_subjects(&self) -> &[DistinguishedName] { &[] }
        fn verify_client_cert(&self, c: &CertificateDer, _: &[CertificateDer], _: UnixTime) -> Result<ClientCertVerified, Error> { self.check(c).map(|_| ClientCertVerified::assertion()) }
        fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> { Err(Error::General("TLS 1.3 only".into())) }
        fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> { self.sig(m, c, d) }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { vec![SignatureScheme::ED25519] }
        fn requires_raw_public_keys(&self) -> bool { true }
    }
    /// A PKCS#8 v1 Ed25519 key from 32 secret bytes (a throwaway test key, made from the clock).
    fn key(salt: u8) -> PrivateKeyDer<'static> {
        let mut d = vec![0x30, 0x2e, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 4, 0x22, 4, 0x20];
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        d.extend(t.to_le_bytes()); d.extend([salt; 16]);
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(d))
    }
    pub fn configs() -> R<(ClientConfig, ServerConfig)> {
        let p: Arc<CryptoProvider> = Arc::new(provider());
        let algs = p.signature_verification_algorithms;
        let make = |s| -> R<Arc<CertifiedKey>> {
            let k = p.key_provider.load_private_key(key(s))?;
            let spki = k.public_key().ok_or("no public key")?;
            Ok(Arc::new(CertifiedKey::new(vec![CertificateDer::from(spki.as_ref().to_vec())], k)))
        };
        let (ck, sk) = (make(1)?, make(2)?);
        let mut c = ClientConfig::builder_with_provider(p.clone()).with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous().with_custom_certificate_verifier(Arc::new(Pin(sk.cert[0].to_vec(), algs)))
            .with_client_cert_resolver(Arc::new(rustls::client::AlwaysResolvesClientRawPublicKeys::new(ck.clone())));
        let mut s = ServerConfig::builder_with_provider(p).with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(Arc::new(Pin(ck.cert[0].to_vec(), algs)))
            .with_cert_resolver(Arc::new(rustls::server::AlwaysResolvesServerRawPublicKeys::new(sk)));
        c.alpn_protocols = vec![b"deckhand/2".to_vec()];
        s.alpn_protocols = c.alpn_protocols.clone();
        Ok((c, s))
    }
    /// A handshake and one message between two in-memory ends.
    pub fn run(a: &[String]) -> R<String> {
        use std::io::{Read, Write};
        let (c, s) = configs()?;
        let mut c = ClientConnection::new(Arc::new(c), ServerName::try_from("deckhand")?.to_owned())?;
        let mut s = ServerConnection::new(Arc::new(s))?;
        c.writer().write_all(arg(a, 0, "over tls").as_bytes())?;
        for _ in 0..4 {
            let mut b = Vec::new();
            while c.wants_write() { c.write_tls(&mut b)?; }
            let mut r = &b[..]; while !r.is_empty() { s.read_tls(&mut r)?; s.process_new_packets()?; }
            let mut b = Vec::new();
            while s.wants_write() { s.write_tls(&mut b)?; }
            let mut r = &b[..]; while !r.is_empty() { c.read_tls(&mut r)?; c.process_new_packets()?; }
        }
        let mut b = [0; 64];
        let n = s.reader().read(&mut b)?;
        Ok(format!("{:?} {}", s.negotiated_cipher_suite().map(|x| x.suite()), String::from_utf8_lossy(&b[..n])))
    }
}

#[cfg(feature = "quinn")]
fn quic(a: &[String]) -> R<String> {
    use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
    use std::{sync::Arc, time::Duration};
    let msg = arg(a, 0, "over quic");
    rt()?.block_on(async move {
        let (c, s) = tls::configs()?;
        let mut t = quinn::TransportConfig::default();
        t.max_idle_timeout(Some(Duration::from_secs(30).try_into()?)).keep_alive_interval(Some(Duration::from_secs(1)));
        let mut sc = quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(s)?));
        sc.transport_config(Arc::new(t));
        let srv = quinn::Endpoint::server(sc, "127.0.0.1:0".parse()?)?;
        let at = srv.local_addr()?;
        let mut cli = quinn::Endpoint::client("127.0.0.1:0".parse()?)?;
        cli.set_default_client_config(quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(c)?)));
        let done = tokio::spawn(async move {
            let conn = srv.accept().await.ok_or("closed")?.await?;
            let (mut tx, mut rx) = conn.accept_bi().await?;
            let b = rx.read_to_end(1 << 16).await?;
            tx.set_priority(1)?;
            tx.write_all(&b).await?;
            tx.finish()?;
            conn.closed().await;
            R::Ok(())
        });
        let conn = cli.connect(at, "deckhand")?.await?;
        let (mut tx, mut rx) = conn.open_bi().await?;
        tx.write_all(msg.as_bytes()).await?;
        tx.finish()?;
        let b = rx.read_to_end(1 << 16).await?;
        conn.close(0u32.into(), b"bye");
        done.await??;
        Ok(format!("{} rtt {}", String::from_utf8_lossy(&b), conn.rtt().as_micros() > 0))
    })
}

#[cfg(feature = "tcp")]
fn tcp(a: &[String]) -> R<String> {
    use futures_util::{AsyncReadExt, AsyncWriteExt, future::poll_fn};
    use std::sync::Arc;
    use tokio::net::{TcpListener, TcpStream};
    use tokio_util::compat::TokioAsyncReadCompatExt;
    use yamux::{Config, Connection, Mode};
    let msg = arg(a, 0, "over tcp");
    rt()?.block_on(async move {
        let (c, s) = tls::configs()?;
        let l = TcpListener::bind("127.0.0.1:0").await?;
        let at = l.local_addr()?;
        tokio::spawn(async move {
            let io = tokio_rustls::TlsAcceptor::from(Arc::new(s)).accept(l.accept().await?.0).await?;
            let mut y = Connection::new(io.compat(), Config::default(), Mode::Server);
            while let Some(Ok(mut st)) = poll_fn(|cx| y.poll_next_inbound(cx)).await {
                tokio::spawn(async move { let mut b = [0; 64]; let n = st.read(&mut b).await?; st.write_all(&b[..n]).await?; st.close().await });
            }
            std::io::Result::Ok(())
        });
        let io = tokio_rustls::TlsConnector::from(Arc::new(c)).connect("deckhand".try_into()?, TcpStream::connect(at).await?).await?;
        let mut y = Connection::new(io.compat(), Config::default(), Mode::Client);
        let mut st = poll_fn(|cx| y.poll_new_outbound(cx)).await?;
        tokio::spawn(async move { while let Some(Ok(_)) = poll_fn(|cx| y.poll_next_inbound(cx)).await {} });
        st.write_all(msg.as_bytes()).await?;
        let mut b = [0; 64];
        let n = st.read(&mut b).await?;
        Ok(String::from_utf8_lossy(&b[..n]).into_owned())
    })
}

#[cfg(feature = "crypto")]
fn crypto(a: &[String]) -> R<String> {
    use aes_gcm::{Aes128Gcm, KeyInit, aead::Aead};
    use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
    use p256::{PublicKey, SecretKey, ecdh, ecdsa};
    use sha2::{Digest, Sha256, Sha512};
    let e = |e: &str| e.to_owned();
    let msg = arg(a, 0, "update.tar.gz");
    let h: [u8; 32] = Sha256::digest(msg.as_bytes()).into();
    let h2 = Sha512::digest(h);
    // updates: an Ed25519 signature over the manifest
    let sk = SigningKey::from_bytes(&h);
    let sig = sk.sign(msg.as_bytes());
    VerifyingKey::from_bytes(sk.verifying_key().as_bytes())?.verify_strict(msg.as_bytes(), &sig)?;
    // Web Push: VAPID (ES256), ECDH, HKDF, AES-128-GCM
    let p = SecretKey::from_slice(&h)?;
    let v: ecdsa::Signature = ecdsa::SigningKey::from(&p).sign(msg.as_bytes());
    let peer = PublicKey::from_sec1_bytes(&p.public_key().to_sec1_bytes())?;
    ecdsa::signature::Verifier::verify(&ecdsa::VerifyingKey::from(&peer), msg.as_bytes(), &v)?;
    let shared = ecdh::diffie_hellman(p.to_nonzero_scalar(), peer.as_affine());
    let (mut k, mut n) = ([0u8; 16], [0u8; 12]);
    let hk = hkdf::Hkdf::<Sha256>::new(Some(&h2[..16]), shared.raw_secret_bytes());
    hk.expand(b"Content-Encoding: aes128gcm\0", &mut k).map_err(|_| e("hkdf"))?;
    hk.expand(b"Content-Encoding: nonce\0", &mut n).map_err(|_| e("hkdf"))?;
    let c = Aes128Gcm::new(&k.into());
    let x = c.encrypt(&n.into(), msg.as_bytes()).map_err(|_| e("seal"))?;
    let y = c.decrypt(&n.into(), &x[..]).map_err(|_| e("open"))?;
    Ok(format!("{} bytes sealed, {}", x.len(), y == msg.as_bytes()))
}

#[cfg(feature = "text")]
fn text(a: &[String]) -> R<String> {
    let mut d: toml_edit::DocumentMut = arg(a, 0, "# a job\nname = \"x\"\n[when]\ncron = \"0 9 * * 1\"\n").parse()?;
    d["when"]["zone"] = toml_edit::value("Europe/Paris");
    let z = jiff::Timestamp::now().in_tz(d["when"]["zone"].as_str().unwrap_or("UTC"))?;
    let next = z.checked_add(jiff::Span::new().days(1).hours(3))?.start_of_day()?;
    let back: jiff::ZonedDateTime = next.to_string().parse()?;
    Ok(format!("{} bytes, {} {}", d.to_string().len(), back.strftime("%A %H:%M"), next.since(&z)?.total(jiff::Unit::Hour)? > 0.0))
}

#[cfg(feature = "quickjs")]
mod js {
    use super::*;
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    #[repr(C)] #[derive(Clone, Copy)] struct Value { u: u64, tag: i64 }
    unsafe extern "C" {
        fn dh_js_new(mem: usize, stack: usize, i: extern "C" fn(*mut c_void, *mut c_void) -> c_int, ud: *mut c_void) -> *mut c_void;
        fn dh_js_run(g: *mut c_void, f: extern "C" fn(*mut c_void), ud: *mut c_void) -> bool;
        fn dh_js_free(g: *mut c_void) -> usize;
        fn dh_js_context(g: *mut c_void) -> *mut c_void;
        fn dh_js_runtime(g: *mut c_void) -> *mut c_void;
        fn JS_Eval(c: *mut c_void, s: *const c_char, n: usize, f: *const c_char, flags: c_int) -> Value;
        fn JS_FreeValue(c: *mut c_void, v: Value);
        fn JS_ToCStringLen2(c: *mut c_void, n: *mut usize, v: Value, cesu: bool) -> *const c_char;
        fn JS_FreeCString(c: *mut c_void, s: *const c_char);
        fn JS_ExecutePendingJob(r: *mut c_void, c: *mut *mut c_void) -> c_int;
        fn JS_NewCFunction2(c: *mut c_void, f: extern "C" fn(*mut c_void, Value, c_int, *const Value) -> Value, n: *const c_char, len: c_int, proto: c_int, magic: c_int) -> Value;
        fn JS_GetGlobalObject(c: *mut c_void) -> Value;
        fn JS_SetPropertyStr(c: *mut c_void, o: Value, n: *const c_char, v: Value) -> c_int;
        fn JS_JSONStringify(c: *mut c_void, o: Value, r: Value, s: Value) -> Value;
        fn JS_GetException(c: *mut c_void) -> Value;
    }
    const UNDEF: Value = Value { u: 0, tag: 3 };
    extern "C" fn never(_: *mut c_void, _: *mut c_void) -> c_int { 0 }
    extern "C" fn host(_: *mut c_void, _: Value, n: c_int, a: *const Value) -> Value { if n > 0 { unsafe { *a } } else { UNDEF } }
    struct Job { g: *mut c_void, src: CString, out: String }
    extern "C" fn go(ud: *mut c_void) {
        // SAFETY: ud is the Job run() passes; the VM lives until dh_js_free
        unsafe {
            let j = &mut *(ud as *mut Job);
            let c = dh_js_context(j.g);
            let global = JS_GetGlobalObject(c);
            JS_SetPropertyStr(c, global, c"host".as_ptr(), JS_NewCFunction2(c, host, c"host".as_ptr(), 1, 0, 0));
            let mut v = JS_Eval(c, j.src.as_ptr(), j.src.as_bytes().len(), c"a.js".as_ptr(), 0);
            if v.tag == 6 { v = JS_GetException(c) }
            let mut x = std::ptr::null_mut();
            while JS_ExecutePendingJob(dh_js_runtime(j.g), &mut x) > 0 {}
            let s = JS_JSONStringify(c, v, UNDEF, UNDEF);
            let p = JS_ToCStringLen2(c, std::ptr::null_mut(), s, false);
            if !p.is_null() { j.out = CStr::from_ptr(p).to_string_lossy().into_owned(); JS_FreeCString(c, p) }
            JS_FreeValue(c, s); JS_FreeValue(c, v); JS_FreeValue(c, global);
        }
    }
    static PRELUDE: &str = include_str!(env!("U1_PRELUDE"));
    pub fn run(a: &[String]) -> R<String> {
        let src = CString::new(arg(a, 0, "({n: [1,2,3].map(x => host(x) * 2), s: 'a-b'.replace(/-/u, '+'), b: 2n ** 70n > 1n})"))?;
        // SAFETY: the calls guard.c documents, in its order
        unsafe {
            let g = dh_js_new(64 << 20, 256 << 10, never, std::ptr::null_mut());
            if g.is_null() { return Err("no VM".into()) }
            let mut j = Job { g, src, out: String::new() };
            let ok = dh_js_run(g, go, &mut j as *mut Job as *mut c_void);
            let left = dh_js_free(g);
            Ok(format!("{} {ok} left {left}, prelude {}", j.out, PRELUDE.lines().count()))
        }
    }
}
