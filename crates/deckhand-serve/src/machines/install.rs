//! The only bytes sent for an install are the signed archive that passed the release checks, held unchanged in memory.

use super::Failure;
use crate::versions::VERSION;
use deckhand_files::program::{GRACE, RunLimits, run};
use deckhand_release::{CoreArchive, Digest, Offer, PublicKey, SIG_FILE_MAX, Target, Version, core_name};
use std::{process::Command, time::Duration};

const MAX: usize = 128 << 20;

pub struct Package {
    pub(super) version: Version,
    pub(super) target: Target,
    pub(super) bytes: Vec<u8>,
    pub(super) digest: Digest,
}
impl Package {
    pub fn release(target: Target, stop: &dyn Fn() -> bool) -> Result<Self, Failure> {
        let version = VERSION.parse().map_err(|_| Failure::Package)?;
        let name = core_name(version, target);
        let get = |suffix: &str, limit: usize| {
            let url = format!("https://github.com/McFalljb/deckhand/releases/download/v{version}/{name}{suffix}");
            let mut curl = Command::new("/usr/bin/curl");
            curl.args(["-q", "--fail", "--silent", "--location", "--proto", "=https", "--max-time", "120", "--max-filesize", &limit.to_string(), "--", &url]);
            let out = run(curl, &[], RunLimits { time: Duration::from_secs(125), grace: GRACE, output: limit }, stop).map_err(|_| Failure::Package)?;
            if out.code != 0 || out.bytes.is_empty() {
                return Err(Failure::Package);
            }
            Ok(out.bytes)
        };
        let sig = get(".sig", SIG_FILE_MAX as usize)?;
        let sig = std::str::from_utf8(&sig).map_err(|_| Failure::Package)?;
        let bytes = get("", MAX)?;
        Self::check(target, version, Offer { name: &name, bytes: &bytes, sig }, &PublicKey::of_releases())
    }

    pub fn check(target: Target, version: Version, offer: Offer<'_>, key: &PublicKey) -> Result<Self, Failure> {
        if offer.bytes.is_empty() || offer.bytes.len() > MAX || offer.sig.len() as u64 > SIG_FILE_MAX {
            return Err(Failure::Package);
        }
        let archive = CoreArchive::check(offer, key, target, None, 1 << 30).map_err(|_| Failure::Package)?;
        if archive.version() != version {
            return Err(Failure::Package);
        }
        Ok(Self { version, target, bytes: offer.bytes.to_vec(), digest: Digest::of(offer.bytes)? })
    }
}
