//! The keys, and the `.sig` file.

use std::fmt;
use std::str::FromStr;

use base64::Engine;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::{DecodePaddingMode, general_purpose::STANDARD};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

use crate::{Asset, CdHash, Digest, Manifest, Refused, Target, Version};

/// What releases are signed with. The private half is on the release signer's Mac only.
const RELEASE_KEY: &str = "WLmBpaet8DK5313TmDQz0PdG2QDwJI684gSeYrcFyLI=";

const SIG_HEAD: &str = "deckhand-update-sig v3";
/// The most bytes a `.sig` file may have, far above the 200 it has. Read no more than one byte beyond it.
pub const SIG_FILE_MAX: u64 = 4096;
/// Stands where an app has its CDHash.
pub(crate) const NO_CDHASH: &str = "none";

/// Reads what the apps installed today read: padding may be missing, and the unused bits of the last digit may be set.
const LENIENT: GeneralPurpose =
    GeneralPurpose::new(&base64::alphabet::STANDARD, GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true).with_decode_padding_mode(DecodePaddingMode::Indifferent));

fn decode<const N: usize>(text: &str) -> Option<[u8; N]> {
    LENIENT.decode(text.trim()).ok()?.try_into().ok()
}

/// Not an Ed25519 key: 32 bytes in base64.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadKey;

/// Checks signatures. Its text is base64.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicKey(VerifyingKey);

impl FromStr for PublicKey {
    type Err = BadKey;

    fn from_str(text: &str) -> Result<Self, BadKey> {
        let key = decode(text).and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok());
        key.map(PublicKey).ok_or(BadKey)
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&STANDARD.encode(self.0.as_bytes()))
    }
}

impl PublicKey {
    /// The key of Deckhand's releases.
    pub fn of_releases() -> Self {
        RELEASE_KEY.parse().expect("a test parses it")
    }

    /// Whether `sig`, the `.sig` file's text, is good for this app zip. Returns the CDHash that the unpacked
    /// app must have.
    pub fn check_app(&self, version: Version, zip: &Digest, sig: &str) -> Result<CdHash, Refused> {
        let (cdhash, signature) = parse_sig(sig).ok_or(Refused::SigFile)?;
        let cdhash: CdHash = cdhash.parse().map_err(|_| Refused::SigFile)?;
        self.check(&Manifest { version, asset: Asset::App(cdhash.clone()), digest: zip.clone() }, &signature)?;
        Ok(cdhash)
    }

    /// Whether `sig`, the `.sig` file's text, is good for this core archive. To install one, use
    /// [`CoreArchive::check`](crate::CoreArchive::check), which also looks at what is inside.
    pub fn check_core(&self, version: Version, target: Target, archive: &Digest, sig: &str) -> Result<(), Refused> {
        let (cdhash, signature) = parse_sig(sig).ok_or(Refused::SigFile)?;
        if cdhash != NO_CDHASH {
            return Err(Refused::SigFile);
        }
        self.check(&Manifest { version, asset: Asset::Core(target), digest: archive.clone() }, &signature)
    }

    fn check(&self, manifest: &Manifest, signature: &Signature) -> Result<(), Refused> {
        self.0.verify_strict(manifest.to_string().as_bytes(), signature).map_err(|_| Refused::Signature)
    }
}

/// The CDHash as written, in lower case, and the signature.
fn parse_sig(text: &str) -> Option<(String, Signature)> {
    if text.len() as u64 > SIG_FILE_MAX {
        return None;
    }
    let mut lines = text.trim_end_matches('\n').lines();
    if lines.next()? != SIG_HEAD {
        return None;
    }
    let cdhash = lines.next()?.strip_prefix("cdhash ")?.to_ascii_lowercase();
    let signature = decode(lines.next()?.strip_prefix("signature ")?)?;
    if lines.next().is_some() { None } else { Some((cdhash, Signature::from_bytes(&signature))) }
}

/// Signs releases. It has no `Debug`, so it can't end up in a log.
pub struct PrivateKey(SigningKey);

impl FromStr for PrivateKey {
    type Err = BadKey;

    fn from_str(text: &str) -> Result<Self, BadKey> {
        decode(text).map(PrivateKey::from_seed).ok_or(BadKey)
    }
}

impl PrivateKey {
    /// The seed is the key: 32 bytes from the system's random source.
    pub fn from_seed(seed: [u8; 32]) -> Self {
        PrivateKey(SigningKey::from_bytes(&seed))
    }

    /// The seed in base64, for the key file. Never print it.
    pub fn secret_text(&self) -> String {
        STANDARD.encode(self.0.as_bytes())
    }

    pub fn public(&self) -> PublicKey {
        PublicKey(self.0.verifying_key())
    }

    /// The text of the `.sig` file.
    pub fn sign(&self, manifest: &Manifest) -> String {
        let signature = STANDARD.encode(self.0.sign(manifest.to_string().as_bytes()).to_bytes());
        let cdhash = match &manifest.asset {
            Asset::App(cdhash) => cdhash.to_string(),
            Asset::Core(_) => NO_CDHASH.to_owned(),
        };
        format!("{SIG_HEAD}\ncdhash {cdhash}\nsignature {signature}\n")
    }
}
