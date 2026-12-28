//! The frozen update door (schema/released-update.json). Only the installer checks and switches releases.
use super::{HANDSHAKE, Permit, PublicKey, Raw, bad};
use deckhand_release::{Offer, SIG_FILE_MAX, Target, Version, parse_core_name};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{io, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};

const HELLO: u8 = 1;
const OFFER: u8 = 2;
const RESULT: u8 = 3;
pub(in crate::edge) const BODY_MAX: u32 = 256 << 20;
const TRANSFER: Duration = Duration::from_secs(300);

/// Identity, installed release (none for local builds), and the system to fetch an archive for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub key: PublicKey,
    pub version: Option<Version>,
    pub target: Target,
    pub managed: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hello {
    key: PublicKey,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    version: Option<String>,
    os: String,
    arch: String,
    managed: bool,
}
impl From<Info> for Hello {
    fn from(value: Info) -> Self {
        let target = value.target.to_string();
        let (os, arch) = target.split_once('-').unwrap();
        Self { key: value.key, version: value.version.map(|v| v.to_string()), os: os.into(), arch: arch.into(), managed: value.managed }
    }
}
impl Hello {
    fn check(self, key: PublicKey) -> io::Result<Info> {
        if self.key != key {
            return Err(bad());
        }
        let target = Target::ALL.into_iter().find(|t| t.to_string() == format!("{}-{}", self.os, self.arch)).ok_or_else(bad)?;
        let version = self.version.map(|v| v.parse().map_err(|_| bad())).transpose()?;
        Ok(Info { key, version, target, managed: self.managed })
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub name: String,
    pub bytes: u32,
    pub sig: String,
}
impl Header {
    fn check(&self, here: Info) -> Result<(), Reason> {
        if !here.managed {
            return Err(Reason::Unmanaged);
        }
        let running = here.version.ok_or(Reason::UnknownVersion)?;
        let (version, target) = parse_core_name(&self.name).ok_or(Reason::BadOffer)?;
        if target != here.target {
            return Err(Reason::TargetMismatch);
        }
        if version <= running {
            return Err(Reason::NotNewer);
        }
        if self.bytes > BODY_MAX || self.sig.len() as u64 > SIG_FILE_MAX {
            return Err(Reason::TooLarge);
        }
        if self.bytes == 0 || self.sig.is_empty() {
            return Err(Reason::BadOffer);
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Unmanaged,
    UnknownVersion,
    TargetMismatch,
    NotNewer,
    TooLarge,
    BadOffer,
    Busy,
    StorageError,
}
/// Accepted means the receiver took it, not that the new core runs. Check the next hello.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    Accepted {},
    Refused { reason: Reason },
}

fn limit(kind: u8) -> io::Result<usize> {
    match kind {
        HELLO | RESULT => Ok(256),
        OFFER => Ok(8192),
        _ => Err(bad()),
    }
}
async fn write(out: &mut (impl AsyncWrite + Unpin), kind: u8, value: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|_| bad())?;
    if bytes.len() > limit(kind)? {
        return Err(bad());
    }
    out.write_u8(kind).await?;
    out.write_u32(bytes.len() as u32).await?;
    out.write_all(&bytes).await?;
    out.flush().await
}
async fn read<T: DeserializeOwned>(input: &mut (impl AsyncRead + Unpin), expected: u8) -> io::Result<Option<T>> {
    let mut kind = [0];
    if input.read(&mut kind).await? == 0 {
        return Ok(None);
    }
    if kind[0] != expected {
        return Err(bad());
    }
    let n = input.read_u32().await? as usize;
    if n > limit(expected)? {
        return Err(bad());
    }
    let mut bytes = vec![0; n];
    input.read_exact(&mut bytes).await?;
    // serde also accepts a struct as a positional array. This wire never does.
    if bytes.trim_ascii_start().first() != Some(&b'{') {
        return Err(bad());
    }
    serde_json::from_slice(&bytes).map(Some).map_err(|_| bad())
}
async fn end(input: &mut (impl AsyncRead + Unpin)) -> io::Result<()> {
    if input.read(&mut [0]).await? != 0 {
        return Err(bad());
    }
    Ok(())
}

/// No raw I/O escapes this type, and an exchange consumes it.
pub struct Door {
    io: Raw,
    peer: PublicKey,
    permit: Option<Permit>,
    connection: Option<quinn::Connection>,
}
pub struct Exchange {
    door: Door,
    here: Info,
    pub remote: Info,
}
pub struct Received {
    door: Door,
    pub header: Header,
}
pub enum Receipt {
    Inspected,
    Refused(Reason),
    Archive(Received),
}
impl Door {
    pub(super) fn new(io: Raw, peer: PublicKey, permit: Option<Permit>, connection: Option<quinn::Connection>) -> Self {
        Self { io, peer, permit, connection }
    }
    pub fn peer(&self) -> PublicKey {
        self.peer
    }
    pub async fn hello(mut self, here: Info) -> io::Result<Exchange> {
        timeout(HANDSHAKE, async {
            write(&mut self.io, HELLO, &Hello::from(here)).await?;
            let remote = read::<Hello>(&mut self.io, HELLO).await?.ok_or_else(bad)?.check(self.peer)?;
            Ok(Exchange { door: self, here, remote })
        })
        .await?
    }
    async fn finish(mut self, reply: Option<Reply>) -> io::Result<()> {
        timeout(HANDSHAKE, async {
            if let Some(reply) = reply {
                write(&mut self.io, RESULT, &reply).await?;
            }
            self.io.shutdown().await?;
            // Do not drop the last QUIC handle (implicit close) ahead of our reply.
            if let Some(conn) = self.connection {
                conn.closed().await;
            }
            Ok(())
        })
        .await?
    }
}
impl Exchange {
    /// Client: no file, just the capabilities.
    pub async fn inspect(mut self) -> io::Result<()> {
        if self.door.permit.is_some() {
            return Err(bad());
        }
        timeout(HANDSHAKE, async {
            self.door.io.shutdown().await?;
            end(&mut self.door.io).await
        })
        .await?
    }
    /// Client: distinguish a refusal from a cut, even if the receiver declines before reading the body.
    pub async fn offer(self, offer: Offer<'_>) -> io::Result<Reply> {
        if self.door.permit.is_some() || offer.name.len() > 256 || offer.sig.len() as u64 > SIG_FILE_MAX || offer.bytes.len() > BODY_MAX as usize {
            return Err(bad());
        }
        let header = Header { name: offer.name.into(), bytes: offer.bytes.len() as u32, sig: offer.sig.into() };
        timeout(TRANSFER, async {
            let (mut input, mut out) = tokio::io::split(self.door.io);
            write(&mut out, OFFER, &header).await?;
            let response = async {
                let reply = read::<Reply>(&mut input, RESULT).await?.ok_or_else(bad)?;
                end(&mut input).await?;
                Ok::<_, io::Error>(reply)
            };
            tokio::pin!(response);
            tokio::select! {
                biased;
                sent=async {out.write_all(offer.bytes).await?;out.shutdown().await}=>{
                    let reply=response.await?;
                    if matches!(reply,Reply::Accepted{}) {sent?;}
                    Ok(reply)
                },
                reply=&mut response=>match reply? { Reply::Accepted{}=>Err(bad()), refusal=>Ok(refusal) },
            }
        })
        .await?
    }
    /// Receiver: stream only into private staging, never into the installation. Discard on any failure.
    pub async fn receive(self, sink: &mut (impl AsyncWrite + Unpin)) -> io::Result<Receipt> {
        self.receive_when(sink, || true).await
    }
    /// Reserve staging only after validation. A probe or a stalled header cannot hold the installer.
    pub(in crate::edge) async fn receive_when(mut self, sink: &mut (impl AsyncWrite + Unpin), reserve: impl FnOnce() -> bool) -> io::Result<Receipt> {
        if self.door.permit.is_none() {
            return Err(bad());
        }
        let Some(header) = timeout(HANDSHAKE, read::<Header>(&mut self.door.io, OFFER)).await?? else {
            self.door.finish(None).await?;
            return Ok(Receipt::Inspected);
        };
        if let Err(reason) = header.check(self.here).and_then(|()| reserve().then_some(()).ok_or(Reason::Busy)) {
            self.door.finish(Some(Reply::Refused { reason })).await?;
            return Ok(Receipt::Refused(reason));
        }
        let transfer = async {
            let mut buf = [0u8; 16384];
            let mut left = header.bytes as usize;
            while left != 0 {
                let count = left.min(buf.len());
                self.door.io.read_exact(&mut buf[..count]).await?;
                if sink.write_all(&buf[..count]).await.is_err() {
                    return Ok::<_, io::Error>(false);
                }
                left -= count;
            }
            end(&mut self.door.io).await?;
            Ok(sink.flush().await.is_ok())
        };
        if !timeout(TRANSFER, transfer).await?? {
            self.door.finish(Some(Reply::Refused { reason: Reason::StorageError })).await?;
            return Ok(Receipt::Refused(Reason::StorageError));
        }
        Ok(Receipt::Archive(Received { door: self.door, header }))
    }
}
impl Received {
    /// Installer: call only after CoreArchive::check against the running release and local target.
    pub async fn answer(self, reply: Reply) -> io::Result<()> {
        self.door.finish(Some(reply)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckhand_release::core_name;
    use serde_json::{Value, json};
    use std::{net::Ipv4Addr, sync::Arc};
    use tokio::time::Instant;

    fn here() -> Info {
        Info { key: [1; 32], version: Some("2.0.0".parse().unwrap()), target: Target::LinuxX86_64, managed: true }
    }

    #[tokio::test]
    async fn frozen_frames_match_the_release_and_refuse_every_truncation_or_extra_word() {
        let schema: Value = serde_json::from_str(include_str!("../../../../../schema/released-update.json")).unwrap();
        assert_eq!(schema["alpn"].as_str().unwrap().as_bytes(), super::super::UPDATE);
        assert_eq!(schema["wire"], 1);
        let mut hello = vec![];
        let mut offer = vec![];
        let mut refused = vec![];
        let mut accepted = vec![];
        write(&mut hello, HELLO, &Hello::from(here())).await.unwrap();
        write(&mut offer, OFFER, &Header { name: core_name(here().version.unwrap(), here().target), bytes: 1, sig: "test".into() }).await.unwrap();
        write(&mut refused, RESULT, &Reply::Refused { reason: Reason::NotNewer }).await.unwrap();
        write(&mut accepted, RESULT, &Reply::Accepted {}).await.unwrap();
        assert_eq!(read::<Reply>(&mut accepted.as_slice(), RESULT).await.unwrap(), Some(Reply::Accepted {}));
        for (index, wire, expected) in [
            (0, hello, json!({"key":here().key,"os":"linux","arch":"x86_64","version":"2.0.0","managed":true})),
            (1, offer, json!({"name":"deckhand-core-2.0.0-linux-x86_64.tar.gz","bytes":1,"sig":"test"})),
            (2, refused, json!({"status":"refused","reason":"not_newer"})),
            (2, accepted, json!({"status":"accepted"})),
        ] {
            let frozen = &schema["kinds"][index];
            assert_eq!(frozen["kind"], wire[0]);
            assert_eq!(frozen["max"], limit(wire[0]).unwrap());
            assert_eq!(&wire[1..5], &((wire.len() - 5) as u32).to_be_bytes());
            assert_eq!(serde_json::from_slice::<Value>(&wire[5..]).unwrap(), expected);
            for n in 1..wire.len() {
                assert!(read::<Value>(&mut &wire[..n], wire[0]).await.is_err());
            }
            for n in [limit(wire[0]).unwrap() as u32 + 1, u32::MAX] {
                let mut bytes = vec![wire[0]];
                bytes.extend(n.to_be_bytes());
                assert_eq!(read::<Value>(&mut bytes.as_slice(), wire[0]).await.unwrap_err().kind(), io::ErrorKind::InvalidData);
            }
            for kind in 0..=u8::MAX {
                if kind != wire[0] {
                    assert!(read::<Value>(&mut wire.as_slice(), kind).await.is_err());
                }
            }
            let mut extra = expected;
            extra["command"] = json!(true);
            assert!(match wire[0] {
                HELLO => serde_json::from_value::<Hello>(extra).is_err(),
                OFFER => serde_json::from_value::<Header>(extra).is_err(),
                _ => serde_json::from_value::<Reply>(extra).is_err(),
            });
        }
    }
    #[test]
    fn only_the_authenticated_key_and_known_release_targets_are_accepted() {
        for target in Target::ALL {
            let info = Info { target, ..here() };
            assert_eq!(Hello::from(info).check(info.key).unwrap(), info);
            assert!(Hello::from(info).check([2; 32]).is_err());
            for field in ["os", "arch", "version", "key", "managed"] {
                let mut value = serde_json::to_value(Hello::from(info)).unwrap();
                value.as_object_mut().unwrap().remove(field);
                assert!(serde_json::from_value::<Hello>(value.clone()).is_err(), "missing {field}");
                value[field] = json!("\u{202e}hostile");
                assert!(!serde_json::from_value::<Hello>(value).is_ok_and(|hello| hello.check(info.key).is_ok()));
            }
        }
    }
    #[tokio::test]
    async fn no_installable_receipt_for_a_short_long_or_misdirected_body() {
        let here = here();
        let mut header = Header { name: core_name("2.0.1".parse().unwrap(), here.target), bytes: 2, sig: "test".into() };
        for body in [b"x".as_slice(), b"xyz"] {
            let (mut tx, rx) = tokio::io::duplex(512);
            write(&mut tx, OFFER, &header).await.unwrap();
            tx.write_all(body).await.unwrap();
            tx.shutdown().await.unwrap();
            let permit = Permit::take(&Arc::default(), Ipv4Addr::LOCALHOST.into(), Instant::now()).unwrap();
            let door = Door::new(Box::new(rx), here.key, Some(permit), None);
            let exchange = Exchange { door, here, remote: here };
            assert!(exchange.receive(&mut tokio::io::sink()).await.is_err());
        }
        assert_eq!(header.check(Info { version: None, ..here }), Err(Reason::UnknownVersion));
        assert_eq!(header.check(Info { target: Target::MacosArm64, ..here }), Err(Reason::TargetMismatch));
        header.bytes = BODY_MAX + 1;
        assert_eq!(header.check(here), Err(Reason::TooLarge));
    }
}
