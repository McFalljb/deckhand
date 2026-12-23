//! What a sandbox profile can say, and that it says it in one way (docs/plans/rust-core-rewrite.md §3.12).

use deckhand_protocol::{
    sandbox::{Access, AtPath, BadProfile, FilePlace, FileRule, Network, Places, RULES_MAX, ResolvedSandbox, SandboxProfile},
    text::{GuestPath, HostPath},
};
use proptest::prelude::*;
use serde_json::{Value, json};

fn path(text: &str) -> HostPath {
    HostPath::new(text).unwrap()
}
fn places() -> Places {
    Places { project: path("/home/me/app"), scratch: path("/tmp/scratch-1"), core_socket: path("/run/deckhand/core.sock") }
}
fn rule(place: &str, access: Access) -> FileRule {
    FileRule { place: FilePlace::Path(AtPath { path: path(place) }), access, guest: None }
}
fn resolve(files: Vec<FileRule>) -> Result<ResolvedSandbox, BadProfile> {
    SandboxProfile { files, ..SandboxProfile::read_only() }.resolve(&places())
}

#[test]
fn project_read_only_scratch_writable_core_reachable() {
    let sandbox = SandboxProfile::read_only().resolve(&places()).unwrap();
    for (file, access) in [
        ("/home/me/app/src/main.rs", Access::Read),
        ("/home/me/app", Access::Read),
        ("/tmp/scratch-1/notes", Access::Write),
        ("/tmp/scratch-1", Access::Write),
        // a name that only begins like it
        ("/tmp/scratch-10/x", Access::Read),
        ("/etc/hosts", Access::Read),
    ] {
        assert_eq!(sandbox.access(&path(file)), access, "{file}");
    }
    assert_eq!(sandbox.sockets(), [path("/run/deckhand/core.sock")]);
    assert_eq!(sandbox.network(), Network::Host);

    // The scratch folder in the project, and nothing but the project to be seen.
    let inside = Places { scratch: path("/home/me/app/.scratch"), ..places() };
    let files = json!([{ "place": { "kind": "project" }, "access": "read" }, { "place": { "kind": "scratch" }, "access": "write" }]);
    let profile: SandboxProfile = serde_json::from_value(json!({ "version": "1", "files": files, "sockets": [{ "kind": "core" }], "network": "none" })).unwrap();
    let sandbox = profile.resolve(&inside).unwrap();
    let access = ["/home/me/app/a", "/home/me/app/.scratch/a", "/home/me/other"].map(|file| sandbox.access(&path(file)));
    assert_eq!(access, [Access::Read, Access::Write, Access::None]);
    assert_eq!((sandbox.sockets().len(), sandbox.network()), (1, Network::None));
}

#[test]
fn the_hash_is_of_what_it_says() {
    let hash = |text: &str| serde_json::from_str::<SandboxProfile>(text).unwrap().resolve(&places()).unwrap().hash();
    let one = r#"{"version":"1","files":[{"place":{"kind":"disk"},"access":"read"},{"place":{"kind":"scratch"},"access":"write"}],"sockets":[{"kind":"core"}],"network":"host"}"#;
    // Other keys first, other rules first, one twice, and one that only repeats what is around it.
    let same = r#"{"network":"host","sockets":[{"kind":"core"},{"kind":"core"}],"files":[{"access":"write","place":{"kind":"scratch"}},{"access":"read","place":{"kind":"project"}},{"access":"read","place":{"kind":"disk"}}],"version":"1"}"#;
    assert_eq!(hash(one), hash(same));
    assert_eq!(hash(one), SandboxProfile::read_only().resolve(&places()).unwrap().hash());
    // It is kept with what was started, so it mustn't change by itself. A new meaning is a new version.
    assert_eq!(hash(one).to_string(), "fcb298b3fb5ba371b82381b0b91d1453f196a74f3eba4af51a431423670c6cfd");
    for (what, by) in [("\"write\"", "\"read\""), ("\"network\":\"host\"", "\"network\":\"none\""), ("[{\"kind\":\"core\"}]", "[]"), ("\"disk\"", "\"project\"")] {
        assert!(one.contains(what));
        assert_ne!(hash(one), hash(&one.replacen(what, by, 1)), "{what}");
    }
}

#[test]
fn what_isnt_known_is_refused() {
    let good = serde_json::to_value(SandboxProfile::read_only()).unwrap();
    let read = |json: &Value| serde_json::from_value::<SandboxProfile>(json.clone()).is_ok();
    assert!(read(&good));
    let changed = |at: &str, to: Value| {
        let mut json = good.clone();
        match json.pointer_mut(at) {
            Some(there) => *there = to,
            None => {
                let (parent, key) = at.rsplit_once('/').unwrap();
                json.pointer_mut(parent).unwrap().as_object_mut().unwrap().insert(key.into(), to);
            }
        }
        json
    };
    for (at, to) in [
        ("/version", json!("2")),
        ("/version", json!(1)),
        ("/devices", json!([])),
        ("/network", json!("proxy")),
        ("/files/0/access", json!("append")),
        ("/files/0/follow", json!(true)),
        ("/files/0/place", json!({ "kind": "home" })),
        ("/files/0/place/only", json!("*.rs")),
        ("/sockets/0", json!({ "kind": "docker" })),
    ] {
        assert!(!read(&changed(at, to.clone())), "{at} {to}");
    }
    let resolved = serde_json::to_value(SandboxProfile::read_only().resolve(&places()).unwrap()).unwrap();
    assert!(serde_json::from_value::<ResolvedSandbox>(resolved.clone()).is_ok());
    let mut more = resolved.clone();
    more["seccomp"] = json!("strict");
    assert!(serde_json::from_value::<ResolvedSandbox>(more).is_err());
    // In another order it would have another hash.
    let mut turned = resolved;
    turned["files"].as_array_mut().unwrap().reverse();
    assert!(serde_json::from_value::<ResolvedSandbox>(turned).is_err());
}

#[test]
fn rules_that_disagree_and_crooked_paths_are_refused() {
    assert_eq!(resolve(vec![rule("/a", Access::Read), rule("/a", Access::Write)]), Err(BadProfile::Conflict(path("/a"))));
    for crooked in ["/a/../b", "/a/./b", "/a//b", "/a/"] {
        assert_eq!(resolve(vec![rule(crooked, Access::Read)]), Err(BadProfile::Path(path(crooked))));
    }
    // Two folders under one name inside.
    let named = |host, guest: &str| FileRule { guest: Some(GuestPath::new(guest).unwrap()), ..rule(host, Access::Read) };
    assert_eq!(resolve(vec![named("/a", "/work"), named("/b", "/work")]), Err(BadProfile::Conflict(path("/b"))));
    assert_eq!(resolve(vec![rule("/a", Access::Read); RULES_MAX]), Err(BadProfile::TooManyRules));
}

/// What a folder is called inside is kept, even where its rule repeats what is around it.
#[test]
fn a_name_inside_isnt_left_out() {
    let named = FileRule { guest: Some(GuestPath::new("/work").unwrap()), ..rule("/a/b", Access::Read) };
    let sandbox = resolve(vec![rule("/a", Access::Read), named, rule("/a/b/c", Access::Read)]).unwrap();
    assert_eq!(sandbox.files().iter().map(|mount| mount.guest.as_str()).collect::<Vec<_>>(), ["/a", "/work", "/a/b/c"]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]
    /// Whatever is left out as saying nothing: the innermost rule as written still decides for every file.
    #[test]
    fn resolving_changes_no_answer(
        rules in prop::collection::btree_map("(/[ab]){1,4}", prop::sample::select(Access::ALL), 0..8), file in "(/[ab]){1,5}", shift: prop::sample::Index,
    ) {
        let written: Vec<_> = rules.iter().map(|(at, access)| rule(at, *access)).collect();
        let innermost = rules.iter().filter(|(at, _)| file == **at || file.starts_with(&format!("{at}/"))).max_by_key(|(at, _)| at.len());
        let sandbox = resolve(written.clone()).unwrap();
        prop_assert_eq!(sandbox.access(&path(&file)), innermost.map_or(Access::None, |(_, access)| *access));

        let mut turned = written;
        if !turned.is_empty() {
            let by = shift.index(turned.len());
            turned.rotate_left(by);
        }
        prop_assert_eq!(resolve(turned).unwrap().hash(), sandbox.hash());
        let again: ResolvedSandbox = serde_json::from_value(serde_json::to_value(&sandbox).unwrap()).unwrap();
        prop_assert_eq!(again, sandbox);
    }
}
