//! A released version, as a bundle names it.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// "X.Y.Z" (digits only, no leading zeros, at most 9 digits each). Anything else, a pre-release
/// or a development build's "", is not a version.
pub fn version_parse(s: &str) -> Option<Version> {
    let parts: Vec<&str> = s.splitn(4, '.').collect();
    if parts.len() != 3 {
        return None;
    }
    let mut out = [0u32; 3];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 9 || (p.len() > 1 && p.starts_with('0')) || !p.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        out[i] = p.parse().ok()?;
    }
    Some(Version { major: out[0], minor: out[1], patch: out[2] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_three_plain_numbers_are_a_version() {
        assert_eq!(version_parse("1.20.3"), Some(Version { major: 1, minor: 20, patch: 3 }));
        for part in ["", "01", "-1", "+1", " 1", "1a", "1.2", "1000000000"] {
            for i in 0..3 {
                let mut parts = ["1", "2", "3"];
                parts[i] = part;
                assert!(version_parse(&parts.join(".")).is_none(), "{parts:?}");
            }
        }
    }
}
