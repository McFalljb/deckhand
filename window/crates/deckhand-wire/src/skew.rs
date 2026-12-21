//! Version skew at the framed hello (src/corewire/skew.odin; docs/plans/background-core.md §7.5)
//! and the window floor (§5.3, P5), as pure tables. The window runs `skew_check` on the core's
//! hello reply (`generation`, `version`). A development build has no version (`version_parse`
//! fails): its versions are never compared, only its generation.

/// The framed wire's generation (the hello's `generation`). A breaking change of the window ↔
/// core messages bumps it.
pub const GENERATION: i64 = 1;

/// The oldest core this window works with.
pub const CORE_MIN: Version = Version { major: 0, minor: 2, patch: 0 };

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

/// §7.5's rows, as the window sees the core at hello.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skew {
    /// same generation, core ≥ the app and ≥ CORE_MIN (or a development build): works
    Ok,
    /// same generation, CORE_MIN ≤ core < app: works; a local core is handed over to the bundled one at once
    CoreOlder,
    /// same generation, core < CORE_MIN: a handover to the bundled core; if that fails, out of date
    CoreBelowMin,
    /// "Update Deckhand: its background core is newer than this app"
    CoreNewerGeneration,
    /// locally: hand over to the bundled core
    CoreOlderGeneration,
}

/// app_version, core_version: as sent ("" or not X.Y.Z: a development build, not compared).
pub fn skew_check(app_generation: i64, core_generation: i64, app_version: &str, core_version: &str, core_min: Version) -> Skew {
    if core_generation > app_generation {
        return Skew::CoreNewerGeneration;
    }
    if core_generation < app_generation {
        return Skew::CoreOlderGeneration;
    }
    let Some(cv) = version_parse(core_version) else { return Skew::Ok };
    if cv < core_min {
        return Skew::CoreBelowMin;
    }
    match version_parse(app_version) {
        Some(av) if cv < av => Skew::CoreOlder,
        _ => Skew::Ok,
    }
}

/// What the window says when a core's hello reply shows skew (window_sock.odin's
/// core_skew_message). None: it works.
pub fn core_skew_message(s: Skew) -> Option<&'static str> {
    match s {
        Skew::Ok | Skew::CoreOlder => None,
        Skew::CoreBelowMin => Some("Deckhand's background core is out of date: Quit Deckhand and Stop All Sessions, then open Deckhand again"),
        Skew::CoreNewerGeneration => Some("Update Deckhand: its background core is newer than this app"),
        Skew::CoreOlderGeneration => Some("Deckhand's background core is older than this app: Quit Deckhand and Stop All Sessions, then open Deckhand again"),
    }
}

// ---- the window floor (P5): the core keeps the highest window version attached to it ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Floor {
    Allow,
    BelowFloor,
}

/// A floor of `Version::default()` is none yet.
pub fn window_floor_check(floor: Version, window_version: &str) -> Floor {
    if floor == Version::default() {
        return Floor::Allow;
    }
    match version_parse(window_version) {
        Some(v) if v >= floor => Floor::Allow,
        _ => Floor::BelowFloor, // older, or a floor is set and this window has no version
    }
}

/// A window with this version attached: the floor rises to it, never falls.
pub fn window_floor_raise(floor: Version, window_version: &str) -> Version {
    match version_parse(window_version) {
        Some(v) if floor < v => v,
        _ => floor,
    }
}

/// Use this version: only a ui request from an attached window lowers the floor, and only down.
pub fn window_floor_lower(floor: Version, to: &str, from_attached_ui: bool) -> Option<Version> {
    if !from_attached_ui {
        return None;
    }
    match version_parse(to) {
        Some(v) if v <= floor => Some(v),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // §7.5's rows (skew_test.odin's table).
    #[test]
    fn skew_check_table() {
        let min = Version { major: 0, minor: 2, patch: 0 };
        let rows: &[(i64, i64, &str, &str, Skew)] = &[
            (1, 1, "0.3.0", "0.3.0", Skew::Ok),
            (1, 1, "0.3.0", "0.4.1", Skew::Ok),
            (1, 1, "0.3.0", "0.2.0", Skew::CoreOlder),
            (1, 1, "0.3.0", "0.1.9", Skew::CoreBelowMin),
            (1, 1, "0.3.0", "", Skew::Ok),
            (1, 2, "0.3.0", "0.3.0", Skew::CoreNewerGeneration),
            (2, 1, "0.3.0", "9.9.9", Skew::CoreOlderGeneration),
        ];
        for &(ag, cg, a, c, want) in rows {
            assert_eq!(skew_check(ag, cg, a, c, min), want, "app {ag}/{a:?} core {cg}/{c:?}");
        }
    }

    // An unversioned build skips release comparisons, never the generation or a set floor.
    #[test]
    fn skew_malformed_versions() {
        let floor = Version { major: 1, minor: 2, patch: 3 };
        let mut refused_older = 0;
        let mut refused_newer = 0;
        for part in ["", "01", "-1", "+1", " 1", "1a", "1.2", "1000000000"] {
            for i in 0..3 {
                let mut parts = ["1", "2", "3"];
                parts[i] = part;
                let bad = parts.join(".");
                assert!(version_parse(&bad).is_none(), "parsed {bad:?}");
                assert_eq!(window_floor_check(floor, &bad), Floor::BelowFloor);
                assert_eq!(window_floor_raise(floor, &bad), floor);
                assert_eq!(window_floor_lower(floor, &bad, true), None);
                for (j, want) in [Skew::CoreOlderGeneration, Skew::Ok, Skew::CoreNewerGeneration].into_iter().enumerate() {
                    let got = skew_check(GENERATION, GENERATION + j as i64 - 1, "1.2.3", &bad, CORE_MIN);
                    assert_eq!(got, want, "{bad:?}");
                    refused_older += (got == Skew::CoreOlderGeneration) as i32;
                    refused_newer += (got == Skew::CoreNewerGeneration) as i32;
                }
            }
        }
        assert!(refused_older > 0 && refused_newer > 0);
    }

    #[test]
    fn window_floor_table() {
        let mut f = Version::default();
        assert_eq!(window_floor_check(f, "0.1.0"), Floor::Allow);
        f = window_floor_raise(f, "0.3.0");
        f = window_floor_raise(f, "0.2.5"); // never falls
        assert_eq!(f, Version { major: 0, minor: 3, patch: 0 });
        assert_eq!(window_floor_check(f, "0.3.0"), Floor::Allow);
        assert_eq!(window_floor_check(f, "0.2.9"), Floor::BelowFloor);
        assert_eq!(window_floor_lower(f, "0.2.9", false), None, "only an attached window's ui request lowers it");
        let lowered = window_floor_lower(f, "0.2.9", true).unwrap();
        assert_eq!(window_floor_check(lowered, "0.2.9"), Floor::Allow);
    }

    #[test]
    fn skew_messages() {
        assert_eq!(core_skew_message(Skew::Ok), None);
        assert_eq!(core_skew_message(Skew::CoreOlder), None);
        for s in [Skew::CoreBelowMin, Skew::CoreNewerGeneration, Skew::CoreOlderGeneration] {
            assert!(core_skew_message(s).is_some());
        }
    }
}
