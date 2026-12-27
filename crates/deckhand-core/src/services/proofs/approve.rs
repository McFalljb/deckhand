//! Approval hashing, exact-bytes + resolved-program persistence, authority, ports, symlinks,
//! non-blocking worker reads, views, and `Kept` unread/downgrade safety.

use deckhand_protocol::{
    caller::Placement,
    command::{
        CommandName,
        automation::{ServiceList, ServiceStatus},
    },
    error::ErrorCode,
    id::{PluginId, ServiceId},
    message::ClientMessage,
    plugin::PluginCapability,
    policy::Level,
    version::OrNew,
};
use proptest::prelude::*;

use super::{a_desk, data_dir, disk, list, place, put_exec, save, services_view, set_env};
use crate::{
    engine::testing::{self, Ends, HOME},
    services::{SERVICES_MAX, Services, approve_plugin_service, hash_short, reserved_ports, spec_hash, user_id},
};

const WEB_SPEC: &str = "name = \"Web Server\"\nargv = [\"/bin/cat\"]\nports = [18787]\nhealth = \"tcp:18787\"\nstart = \"manual\"\n";

#[test]
fn approval_hash_matches_golden_and_pins_every_byte_and_program() {
    let toml = "name = \"x\"\nargv = [\"/bin/cat\"]\n";
    let h = spec_hash(toml, &place("/bin/cat"));
    assert_eq!(h.to_string(), "2c0f4c7a97e1bf3c23718c73bc5aea01c8ceccfa92567bb3d6c1ee94ec2fcb7c");
    assert_eq!(hash_short(&h), 0x2c0f_4c7a_97e1_bf3c);

    // Changing resolved program changes hash.
    assert_ne!(spec_hash(toml, &place("/usr/bin/cat")), h);

    // Flipping any byte of the spec changes hash.
    for i in 0..toml.len() {
        let mut bytes = toml.as_bytes().to_vec();
        bytes[i] ^= 1;
        if let Ok(mutated) = std::str::from_utf8(&bytes) {
            assert_ne!(spec_hash(mutated, &place("/bin/cat")), h, "byte {i} did not change hash");
        }
    }

    // Length prefix prevents text and program from trading bytes.
    assert_ne!(spec_hash("ab", &place("/c")), spec_hash("a", &place("/bc")));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn spec_hash_separates_text_and_program(a in "[a-z0-9 =\"\\n]{1,40}", b in "[a-z0-9]{1,12}", c in "[a-z0-9]{1,12}") {
        prop_assume!(b != c);
        let p1 = place(&format!("/{b}"));
        let p2 = place(&format!("/{c}"));
        prop_assert_ne!(spec_hash(&a, &p1), spec_hash(&a, &p2));
    }
}

#[test]
fn save_and_list_approve_persist_round_trip_and_respect_callers() {
    let (mut desk, mut window) = a_desk();
    let secret_val = ["tok", "Live", "Secret99"].concat();
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh"), ("API_KEY", &secret_val)]);

    let spec = format!(
        "name = \"Web Server\"\ndescription = \"serves {HOME}/secret-dir/site with {secret_val}\"\nargv = [\"/bin/cat\"]\nports = [18787]\nhealth = \"tcp:18787\"\npass_env = [\"API_KEY\"]\nstart = \"manual\"\n"
    );
    let reply = save(&mut desk, &mut window, &spec, None, None).unwrap();
    assert_eq!(reply.service, user_id("web-server").unwrap());
    assert_eq!(reply.hash, spec_hash(&spec, &place("/bin/cat")));
    assert_eq!(reply.program.as_ref().map(|p| p.as_str()), Some("/bin/cat"));

    // File written on disk with exact bytes.
    let spec_disk_path = format!("{}/services/web-server/service.toml", data_dir(&desk));
    assert_eq!(disk(&desk).get(&spec_disk_path).as_deref(), Some(spec.as_bytes()));

    // Paired Mac window (`UserElsewhere`) sees rows without host paths or env secrets.
    let mut paired = desk.pairs(testing::a_machine()).unwrap();
    let paired_rows = list(&mut desk, &mut paired, None).unwrap();
    assert_eq!(paired_rows.services.len(), 1);
    let prow = &paired_rows.services[0];
    assert!(!prow.description.as_ref().unwrap().as_str().contains("secret-dir"), "paired window must not see host path: {:?}", prow.description);
    assert!(!prow.description.as_ref().unwrap().as_str().contains(&secret_val), "env secret must be redacted: {:?}", prow.description);

    // Browser gets rows without paths and NO ServiceText, and cannot save.
    let mut browser = desk.browser();
    let browser_list = list(&mut desk, &mut browser, Some(reply.service.clone())).unwrap();
    assert_eq!(browser_list.text, None, "browser never gets ServiceText");
    let brow = &browser_list.services[0];
    assert!(!brow.description.as_ref().unwrap().as_str().contains("secret-dir"));
    assert!(!brow.description.as_ref().unwrap().as_str().contains(&secret_val));
    assert_eq!(save(&mut desk, &mut browser, WEB_SPEC, None, None).unwrap_err().code(), ErrorCode::UserOnly);

    // Local view exposes host path in description (still with env secret redacted!).
    let view = services_view(&mut desk, &mut window).expect("local window sees services view");
    let lrow = &view.0[&reply.service];
    assert!(lrow.description.as_ref().unwrap().as_str().contains("secret-dir"));
    assert!(!lrow.description.as_ref().unwrap().as_str().contains(&secret_val));
    assert_eq!(lrow.placement, Placement::Host);

    // Stale hash rejected on update; matching hash succeeds from paired window too.
    let wrong_hash = spec_hash("name = \"other\"\nargv = [\"/bin/cat\"]\n", &place("/bin/cat"));
    assert_eq!(save(&mut desk, &mut paired, WEB_SPEC, Some(reply.service.clone()), Some(wrong_hash)).unwrap_err().code(), ErrorCode::Stale);
    let updated = save(&mut desk, &mut paired, WEB_SPEC, Some(reply.service.clone()), Some(reply.hash)).unwrap();
    assert_eq!(updated.program, None, "paired save reply omits host program path");
    assert_eq!(updated.hash, spec_hash(WEB_SPEC, &place("/bin/cat")));

    // Paired window receives verbatim ServiceText for review, with host `program` path omitted.
    let paired_detail = list(&mut desk, &mut paired, Some(reply.service.clone())).unwrap();
    let ptext = paired_detail.text.as_ref().expect("paired window receives ServiceText for review");
    assert_eq!(ptext.approved.as_str(), WEB_SPEC);
    assert_eq!(ptext.program, None, "paired window must not receive host program path");

    // Survives core restart with identical row.
    desk.restart(Ends::Killed);
    let mut window2 = desk.window();
    let after = list(&mut desk, &mut window2, Some(reply.service.clone())).unwrap();
    assert_eq!(after.services.len(), 1);
    assert_eq!(after.services[0].hash, updated.hash);
    assert_eq!(after.text.as_ref().unwrap().approved.as_str(), WEB_SPEC);
}

#[test]
fn d10_authority_refuses_agents_scripts_and_plugins_for_save_and_logs() {
    let (mut desk, mut window) = a_desk();
    let _ = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();
    assert!(window.welcome.commands.contains(&OrNew::Known(CommandName::ServiceSave)));
    assert!(window.welcome.commands.contains(&OrNew::Known(CommandName::ServiceLogs)));

    let mut atlas = desk.agent(1, Level::Free);
    let mut script = desk.program(testing::for_script());
    let mut plugin = desk.plugin("demo", PluginCapability::ALL);
    let mut browser = desk.browser();

    for caller in [&mut atlas, &mut script, &mut plugin, &mut browser] {
        assert!(!caller.welcome.commands.contains(&OrNew::Known(CommandName::ServiceSave)));
        assert!(!caller.welcome.commands.contains(&OrNew::Known(CommandName::ServiceLogs)));
        assert_eq!(save(&mut desk, caller, WEB_SPEC, None, None).unwrap_err().code(), ErrorCode::UserOnly);
    }
}

#[test]
fn ports_reserved_even_when_stopped_and_services_max_enforced() {
    let (mut desk, mut window) = a_desk();
    let first = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();

    // Stopped service still reserves port 18787.
    let dup = "name = \"Other\"\nargv = [\"/bin/cat\"]\nports = [18787]\nstart = \"manual\"\n";
    let err = save(&mut desk, &mut window, dup, None, None).unwrap_err();
    assert_eq!(err.code(), ErrorCode::AlreadyExists);
    assert!(err.message().contains("18787"), "{}", err.message());

    // Updating the same service can keep its own port.
    assert!(save(&mut desk, &mut window, WEB_SPEC, Some(first.service.clone()), Some(first.hash)).is_ok());

    // Plugin service seam also enforces port reservation and cannot be edited by `service.save`.
    let plugin = PluginId::named("docs").unwrap();
    let conflict = desk.tries(|cx| approve_plugin_service(cx, plugin.clone(), "web", WEB_SPEC.into(), place("/bin/cat")));
    assert_eq!(conflict.unwrap_err().code(), ErrorCode::AlreadyExists);

    let pspec = "name = \"Plugin Web\"\nargv = [\"/bin/cat\"]\nports = [18888]\nstart = \"manual\"\n";
    let pid = desk.tries(|cx| approve_plugin_service(cx, plugin, "web", pspec.into(), place("/bin/cat"))).unwrap();
    assert_eq!(reserved_ports(desk.model()).get(&18888), Some(&pid));
    assert_eq!(save(&mut desk, &mut window, pspec, Some(pid), None).unwrap_err().code(), ErrorCode::WrongKind);

    // Fill remaining slots up to SERVICES_MAX (currently 2: user + plugin).
    for i in 2..SERVICES_MAX {
        let toml = format!("name = \"Svc {i}\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n");
        save(&mut desk, &mut window, &toml, None, None).unwrap();
    }
    let overflow = "name = \"Too Many\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    assert_eq!(save(&mut desk, &mut window, overflow, None, None).unwrap_err().code(), ErrorCode::NoRoom);
}

#[test]
fn disk_edit_triggers_changed_review_with_newest_text_and_non_blocking_read() {
    let (mut desk, mut window) = a_desk();
    let saved = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();
    let spec_path = format!("{}/services/web-server/service.toml", data_dir(&desk));

    // Edit 1, then Edit 2 (invalid TOML): list(service) reads anew via Pool::Files worker and shows newest text.
    let edit1 = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-u\"]\nports = [18787]\nstart = \"manual\"\n";
    let edit2 = "name = \"Broken";
    disk(&desk).put(&spec_path, edit1);

    // Prove service.list(Some(id)) queues a non-blocking worker instead of reading synchronously (#635).
    let req = window.request(ServiceList { service: Some(saved.service.clone()) });
    desk.says(&window, &ClientMessage::Command(req));
    assert!(desk.is_at_work("ReadSpecWork"), "service.list(id) must read on a worker, not block the core");
    desk.works("");
    let _ = desk.reads(window.link);

    // Second edit (even invalid TOML) is shown as `text.file` while `text.approved` stays the approved bytes.
    disk(&desk).put(&spec_path, edit2);
    let reply = list(&mut desk, &mut window, Some(saved.service.clone())).unwrap();
    assert!(reply.services[0].changed);
    assert_eq!(reply.services[0].status, ServiceStatus::WaitingForReview);
    let text = reply.text.unwrap();
    assert_eq!(text.approved.as_str(), WEB_SPEC);
    assert_eq!(text.file.as_ref().map(|t| t.as_str()), Some(edit2));

    // Re-approving a valid edit clears `changed` and returns to Stopped.
    let reapproved = save(&mut desk, &mut window, edit1, Some(saved.service.clone()), None).unwrap();
    assert_eq!(reapproved.hash, spec_hash(edit1, &place("/bin/cat")));
    let clean = list(&mut desk, &mut window, Some(saved.service)).unwrap();
    assert!(!clean.services[0].changed);
    assert_eq!(clean.services[0].status, ServiceStatus::Stopped);
    assert_eq!(clean.text.unwrap().file, None);
}

#[test]
fn symlinks_are_refused_on_read_and_write() {
    let (mut desk, mut window) = a_desk();
    let saved = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();
    let files = disk(&desk);

    // Replace service.toml with a symlink to another file.
    let decoy = format!("{HOME}/decoy.toml");
    files.put(&decoy, WEB_SPEC);
    let spec_path = format!("{}/services/web-server/service.toml", data_dir(&desk));
    files.delete(&spec_path);
    files.link(&spec_path, &decoy);

    // Reading marks it changed with a refusal note and returns no `file` text.
    let listed = list(&mut desk, &mut window, Some(saved.service.clone())).unwrap();
    assert!(listed.services[0].changed);
    assert!(listed.services[0].note.as_ref().unwrap().as_str().contains("symbolic link"));
    assert_eq!(listed.text.unwrap().file, None);

    // Saving over a symlink is refused with WrongKind.
    assert_eq!(save(&mut desk, &mut window, WEB_SPEC, Some(saved.service), None).unwrap_err().code(), ErrorCode::WrongKind);

    // Symlink at `<data>/services` folder refuses creating any new service.
    let (mut desk2, mut window2) = a_desk();
    let files2 = disk(&desk2);
    files2.folder(format!("{HOME}/elsewhere"));
    files2.link(format!("{}/services", data_dir(&desk2)), format!("{HOME}/elsewhere"));
    assert_eq!(save(&mut desk2, &mut window2, WEB_SPEC, None, None).unwrap_err().code(), ErrorCode::WrongKind);
}

#[test]
fn kept_unread_and_tampered_rows_fail_closed_without_crashing_check() {
    let (mut desk, mut window) = a_desk();
    let ok_svc = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();

    // Inject two unreadable rows directly into the store:
    // 1. A future-version service (unknown key `env = "A=1"` in its spec).
    // 2. A tampered row whose hash doesn't match its spec text.
    let future_toml = "name = \"Later\"\nargv = [\"/bin/cat\"]\nenv = \"A=1\"\n";
    let future_hash = spec_hash(future_toml, &place("/bin/cat"));
    let future_row = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "later",
        "approved": { "toml": future_toml, "program": "/bin/cat", "hash": future_hash, "approved_at": 0 },
        "placement": "host",
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();
    let tampered_row = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "tampered",
        "approved": { "toml": WEB_SPEC, "program": "/bin/cat", "hash": "0".repeat(64), "approved_at": 0 },
        "placement": "host",
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();
    {
        let mut world = desk.there.0.borrow_mut();
        world.store.insert(("services".into(), "\"u/later\"".into()), future_row.clone());
        world.store.insert(("services".into(), "\"u/tampered\"".into()), tampered_row.clone());
    }

    // Restart loads the store: valid row loads, both future and tampered rows go to `unread`, and `check()` passes!
    desk.restart(Ends::Killed);
    let mut window2 = desk.window();
    let listed = list(&mut desk, &mut window2, None).unwrap();
    assert_eq!(listed.services.len(), 1);
    assert_eq!(listed.services[0].service, ok_svc.service);

    // Targeting either unread id fails closed with CoreOutdated (never treated as missing or overwritten).
    for bad_id in ["u/later", "u/tampered"] {
        let id = ServiceId::named(bad_id).unwrap();
        assert_eq!(list(&mut desk, &mut window2, Some(id.clone())).unwrap_err().code(), ErrorCode::CoreOutdated);
        assert_eq!(save(&mut desk, &mut window2, WEB_SPEC, Some(id), None).unwrap_err().code(), ErrorCode::CoreOutdated);
    }

    // Creating a new service named "Later" must NOT collide with unread `u/later`: it picks `u/later-2`.
    let new_later = save(&mut desk, &mut window2, "name = \"Later\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n", None, None).unwrap();
    assert_eq!(new_later.service, user_id("later-2").unwrap());

    // And the unread rows are still preserved untouched in `Kept`.
    assert!(desk.model()[Services].services.has_unread());
    assert_eq!(desk.model()[Services].services.unread().count(), 2);
}

#[test]
fn bare_argv0_resolves_only_on_absolute_path_via_worker() {
    let (mut desk, mut window) = a_desk();
    let files = disk(&desk);
    put_exec(&files, "/opt/bin/mytool", "#!/bin/sh\n");
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "relative/dir::/opt/bin"), ("SHELL", "/bin/zsh")]);

    let spec = "name = \"Tool\"\nargv = [\"mytool\", \"--port\", \"19001\"]\nports = [19001]\nstart = \"manual\"\n";
    let reply = save(&mut desk, &mut window, spec, None, None).unwrap();
    assert_eq!(reply.program.as_ref().map(|p| p.as_str()), Some("/opt/bin/mytool"));
    assert_eq!(reply.hash, spec_hash(spec, &place("/opt/bin/mytool")));

    // Missing program fails with NotFound without writing a file.
    let missing = "name = \"Ghost\"\nargv = [\"no-such-binary-xyz\"]\nstart = \"manual\"\n";
    assert_eq!(save(&mut desk, &mut window, missing, None, None).unwrap_err().code(), ErrorCode::NotFound);
    assert_eq!(disk(&desk).get(format!("{}/services/ghost/service.toml", data_dir(&desk))), None);
}
