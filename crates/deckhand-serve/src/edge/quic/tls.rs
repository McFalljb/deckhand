//! Both directions of both transports authenticate the very key exchanged at pairing (RFC 7250).
use super::{PublicKey, bad};
use deckhand_files::write::{Lasts, write_atomic};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig, SignatureScheme,
    client::{
        AlwaysResolvesClientRawPublicKeys, Resumption,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::verify_tls13_signature_with_raw_key,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    server::{
        AlwaysResolvesServerRawPublicKeys, NoServerSessionStorage,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
    sign::CertifiedKey,
    version::TLS13,
};
use std::{
    fmt,
    fs::{File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::Arc,
};

pub(super) const LIVE: &[u8] = b"deckhand-machine/1";
pub(super) const UPDATE: &[u8] = b"deckhand-update/1";

// Keep the same explicit provider as quinn; this workspace does not enable aws-lc.
#[expect(deprecated, reason = "quinn uses ring; the TLS identities are Ed25519")]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// How this process obtained its machine identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Created the first private key in a clean v2 data folder (no prior store or public identity file).
    CreatedFirst,
    /// Loaded and verified an existing private key file.
    Reused,
    /// Generated a key because `machine.pk8` was absent, while prior core state already existed.
    RecoveredMissing,
}

const PRIOR_STATE: [&str; 5] = ["core.db", "core.db-shm", "core.db-wal", "core.db-journal", "machine.public"];

/// The machine's one private identity. Only the public half leaves this module.
#[derive(Clone)]
pub struct Identity {
    key: Arc<CertifiedKey>,
    public: PublicKey,
}
impl fmt::Display for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("machine identity (private)")
    }
}
impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl Identity {
    /// Use the core's private data directory. Never silently replace a damaged or exposed identity.
    pub fn load_or_create(data: &Path) -> io::Result<Self> {
        Self::open(data).map(|(identity, _)| identity)
    }
    /// Load or create the identity while taking the directory lock (for standalone callers not holding the core lock).
    pub fn open(data: &Path) -> io::Result<(Self, Origin)> {
        // Serialize the absence check and atomic publish without creating a second file of our own.
        let directory = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(data)?;
        directory.lock()?;
        Self::open_in(data, &directory.metadata()?)
    }
    /// Load or create the identity while the caller already holds the core's exclusive directory lock on `data`.
    pub fn open_with_lock(data: &Path, lock: &File) -> io::Result<(Self, Origin)> {
        let directory = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(data)?;
        let (lock_meta, dir_meta) = (lock.metadata()?, directory.metadata()?);
        if lock_meta.dev() != dir_meta.dev() || lock_meta.ino() != dir_meta.ino() || lock_meta.uid() != dir_meta.uid() {
            return Err(bad());
        }
        Self::open_in(data, &dir_meta)
    }
    fn open_in(data: &Path, dir_meta: &std::fs::Metadata) -> io::Result<(Self, Origin)> {
        let path = data.join("machine.pk8");
        let (bytes, origin) = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path) {
            Ok(file) => {
                let meta = file.metadata()?;
                if !meta.is_file() || meta.mode() & 0o7777 != 0o600 || meta.nlink() != 1 || meta.uid() != dir_meta.uid() {
                    return Err(bad());
                }
                let mut bytes = Vec::new();
                file.take(129).read_to_end(&mut bytes)?;
                if bytes.len() > 128 {
                    return Err(bad());
                }
                (bytes, Origin::Reused)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let clean = PRIOR_STATE.iter().all(|name| data.join(name).symlink_metadata().is_err_and(|why| why.kind() == io::ErrorKind::NotFound));
                let key = ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).map_err(|_| bad())?;
                write_atomic(&path, key.as_ref(), 0o600, Lasts::PowerCut).map_err(io::Error::other)?;
                (key.as_ref().to_vec(), if clean { Origin::CreatedFirst } else { Origin::RecoveredMissing })
            }
            Err(e) => return Err(e),
        };
        let key = provider().key_provider.load_private_key(PrivatePkcs8KeyDer::from(bytes).into()).map_err(|_| bad())?;
        let cert = CertificateDer::from(key.public_key().ok_or_else(bad)?.as_ref().to_vec());
        let public = raw(&cert).ok_or_else(bad)?;
        Ok((Self { key: Arc::new(CertifiedKey::new(vec![cert], key)), public }, origin))
    }
    /// The raw Ed25519 key to exchange at pairing.
    pub fn public(&self) -> PublicKey {
        self.public
    }

    pub(super) fn server(&self, peers: &[PublicKey]) -> io::Result<ServerConfig> {
        if peers.contains(&self.public) {
            return Err(bad());
        }
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&TLS13])
            .map_err(|_| bad())?
            .with_client_cert_verifier(Arc::new(Pins(peers.into())))
            .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(self.key.clone())));
        config.alpn_protocols = vec![LIVE.to_vec(), UPDATE.to_vec()];
        config.max_early_data_size = 0;
        config.send_tls13_tickets = 0;
        config.session_storage = Arc::new(NoServerSessionStorage {});
        Ok(config)
    }
    pub(super) fn client(&self, peer: PublicKey, alpn: &[u8]) -> io::Result<ClientConfig> {
        if peer == self.public {
            return Err(bad());
        }
        let mut config = ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&TLS13])
            .map_err(|_| bad())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pins(vec![peer])))
            .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(self.key.clone())));
        config.alpn_protocols = vec![alpn.to_vec()];
        config.resumption = Resumption::disabled();
        config.enable_early_data = false;
        Ok(config)
    }
}

// RFC 8410: algorithm id-Ed25519 without parameters, BIT STRING with zero unused bits.
fn raw(key: &CertificateDer<'_>) -> Option<PublicKey> {
    key.as_ref().strip_prefix(b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00")?.try_into().ok()
}
pub(super) fn peer(certs: &[CertificateDer<'_>]) -> io::Result<PublicKey> {
    let [key] = certs else { return Err(bad()) };
    raw(key).ok_or_else(bad)
}
#[derive(Debug)]
struct Pins(Vec<PublicKey>);
impl Pins {
    fn check(&self, key: &CertificateDer<'_>, extra: &[CertificateDer<'_>]) -> Result<(), Error> {
        if extra.is_empty() && raw(key).is_some_and(|k| self.0.contains(&k)) { Ok(()) } else { Err(Error::InvalidCertificate(CertificateError::UnknownIssuer)) }
    }
}
// Checking the pin is not proof of possession. Require CertificateVerify in both roles.
macro_rules! proof {
    () => {
        fn requires_raw_public_keys(&self) -> bool {
            true
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            vec![SignatureScheme::ED25519]
        }
        fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            Err(Error::InvalidCertificate(CertificateError::BadSignature))
        }
        fn verify_tls13_signature(&self, msg: &[u8], key: &CertificateDer<'_>, sig: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            verify_tls13_signature_with_raw_key(msg, &key.as_ref().into(), sig, &provider().signature_verification_algorithms)
        }
    };
}
impl ServerCertVerifier for Pins {
    proof!();
    fn verify_server_cert(&self, key: &CertificateDer<'_>, extra: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, Error> {
        self.check(key, extra)?;
        Ok(ServerCertVerified::assertion())
    }
}
impl ClientCertVerifier for Pins {
    proof!();
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, key: &CertificateDer<'_>, extra: &[CertificateDer<'_>], _: UnixTime) -> Result<ClientCertVerified, Error> {
        self.check(key, extra)?;
        Ok(ClientCertVerified::assertion())
    }
}
