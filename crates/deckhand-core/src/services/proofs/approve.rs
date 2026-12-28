//! Approval hashing, exact-bytes + resolved-program persistence, authority, ports, symlinks,
//! non-blocking worker reads, views, and `Kept` unread/downgrade safety.

use std::time::Duration;

use deckhand_protocol::{
    caller::{Caller, Placement},
    command::{
        CommandName,
        automation::{ServiceList, ServiceLogs, ServiceSave, ServiceStatus},
        library::{LedgerKind, LedgerList},
    },
    error::ErrorCode,
    id::{PluginId, SandboxId, ServiceId},
    limits::ID_BYTES_MAX,
    message::ClientMessage,
    plugin::PluginCapability,
    policy::Level,
    text::Text,
    version::OrNew,
};
use proptest::prelude::*;

use super::{a_desk, data_dir, disk, extract_answer, list, place, put_exec, save, send, services_view, set_env};
use crate::{
    engine::testing::{self, Ends, HOME},
    limits::CANCEL_WAIT,
    services::{SERVICES_MAX, Services, approve_plugin_service, capture_spec_image, hash_short, port_conflict, reserved_ports, spec_hash, user_id, write_spec_file},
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

    // Paired Mac window (`UserElsewhere`) sees rows and `view.services` without host paths or env secrets.
    let mut paired = desk.pairs(testing::a_machine()).unwrap();
    let paired_rows = list(&mut desk, &mut paired, None).unwrap();
    assert_eq!(paired_rows.services.len(), 1);
    let prow = &paired_rows.services[0];
    assert!(!prow.description.as_ref().unwrap().as_str().contains("secret-dir"), "paired window must not see host path: {:?}", prow.description);
    assert!(!prow.description.as_ref().unwrap().as_str().contains(&secret_val), "env secret must be redacted: {:?}", prow.description);
    let paired_view = services_view(&mut desk, &mut paired).expect("paired window sees services view");
    let pvrow = &paired_view.0[&reply.service];
    assert!(!pvrow.description.as_ref().unwrap().as_str().contains("secret-dir"), "paired view must omit host path: {:?}", pvrow.description);
    assert!(!pvrow.description.as_ref().unwrap().as_str().contains(&secret_val), "paired view must redact env secret: {:?}", pvrow.description);

    // Browser gets rows and `view.services` without paths, NO ServiceText, and cannot save.
    let mut browser = desk.browser();
    let browser_list = list(&mut desk, &mut browser, Some(reply.service.clone())).unwrap();
    assert_eq!(browser_list.text, None, "browser never gets ServiceText");
    let brow = &browser_list.services[0];
    assert!(!brow.description.as_ref().unwrap().as_str().contains("secret-dir"));
    assert!(!brow.description.as_ref().unwrap().as_str().contains(&secret_val));
    let browser_view = services_view(&mut desk, &mut browser).expect("browser sees services view");
    let bvrow = &browser_view.0[&reply.service];
    assert!(!bvrow.description.as_ref().unwrap().as_str().contains("secret-dir"), "browser view must omit host path: {:?}", bvrow.description);
    assert!(!bvrow.description.as_ref().unwrap().as_str().contains(&secret_val), "browser view must redact env secret: {:?}", bvrow.description);
    assert_eq!(save(&mut desk, &mut browser, WEB_SPEC, None, None).unwrap_err().code(), ErrorCode::UserOnly);

    // Caller without `Services` capability gets no `view.services`.
    let mut no_cap_plugin = desk.plugin("nocap", &[]);
    assert_eq!(services_view(&mut desk, &mut no_cap_plugin), None);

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

    // Ledger records both create and update with exact caller attribution.
    let ledger_reply = send(&mut desk, &mut window, LedgerList { kind: Some(LedgerKind::Settings), after: None, limit: None }).unwrap();
    assert_eq!(ledger_reply.changes.len(), 2, "expected create + update ledger entries: {:?}", ledger_reply.changes);
    let saved_entry = &ledger_reply.changes[0];
    assert_eq!(saved_entry.kind, LedgerKind::Settings);
    assert_eq!(saved_entry.action.as_str(), "saved");
    assert_eq!(saved_entry.path.as_str(), format!("service {}", reply.service));
    assert_eq!(saved_entry.by, Some(paired.welcome.caller.clone()));
    let created_entry = &ledger_reply.changes[1];
    assert_eq!(created_entry.kind, LedgerKind::Settings);
    assert_eq!(created_entry.action.as_str(), "created");
    assert_eq!(created_entry.path.as_str(), format!("service {}", reply.service));
    assert_eq!(created_entry.by, Some(Caller::UserHere {}));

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
    let service = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap().service;
    assert!(window.welcome.commands.contains(&OrNew::Known(CommandName::ServiceSave)));
    assert!(window.welcome.commands.contains(&OrNew::Known(CommandName::ServiceLogs)));

    use crate::policy::{self, Origin, StartedBy};
    use deckhand_protocol::{agent::Confinement, caller::AgentRole, id::AgentId};
    let mut tab = desk.agent(1, Level::Free);
    let [mut atlas, mut job] = [(2, AgentRole::Atlas), (3, AgentRole::Job)].map(|(n, role)| {
        let agent = AgentId::here(n);
        desk.does(|cx| policy::begins(cx, agent, Origin::new(StartedBy::User { role, asked: None }, None, Confinement::None, true)).unwrap());
        let mut token = testing::for_agent(n);
        token.caller = Caller::Agent { agent, role };
        let caller = desk.program(token);
        assert_eq!(caller.welcome.caller, Caller::Agent { agent, role });
        caller
    });
    let mut script = desk.program(testing::for_script());
    let mut plugin = desk.plugin("demo", PluginCapability::ALL);
    let mut browser = desk.browser();

    for caller in [&mut tab, &mut atlas, &mut job, &mut script, &mut plugin, &mut browser] {
        assert!(!caller.welcome.commands.contains(&OrNew::Known(CommandName::ServiceSave)));
        assert!(!caller.welcome.commands.contains(&OrNew::Known(CommandName::ServiceLogs)));
        assert_eq!(save(&mut desk, caller, WEB_SPEC, None, None).unwrap_err().code(), ErrorCode::UserOnly);
        let read = ServiceLogs { service: service.clone(), after: None, max_bytes: None, log: None };
        assert_eq!(send(&mut desk, caller, read).unwrap_err().code(), ErrorCode::UserOnly);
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

#[test]
fn concurrent_saves_and_creates_refuse_without_clobbering_or_orphaning_disk() {
    let (mut desk, mut window) = a_desk();
    let mut paired = desk.pairs(testing::a_machine()).unwrap();
    let initial = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();
    let spec_path = format!("{}/services/web-server/service.toml", data_dir(&desk));

    // 1. Two concurrent updates to the same service with the same approved hash.
    let spec_v1 = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-v1\"]\nports = [18787]\nstart = \"manual\"\n";
    let spec_v2 = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-v2\"]\nports = [18787]\nstart = \"manual\"\n";
    let req1 = window.request(ServiceSave { toml: Text::new(spec_v1).unwrap(), service: Some(initial.service.clone()), hash: Some(initial.hash) });
    let req2 = paired.request(ServiceSave { toml: Text::new(spec_v2).unwrap(), service: Some(initial.service.clone()), hash: Some(initial.hash) });
    let (id1, id2) = (req1.id, req2.id);
    desk.says(&window, &ClientMessage::Command(req1));
    desk.says(&paired, &ClientMessage::Command(req2));

    // Finish both resolves before the first write runs: the loser must be refused BEFORE touching disk!
    desk.works("ResolveForSave");
    desk.works("ResolveForSave");
    let losing = extract_answer::<ServiceSave>(id2, desk.reads(paired.link)).expect("second concurrent save must be refused before writing");
    assert!(matches!(losing.unwrap_err().code(), ErrorCode::Busy | ErrorCode::Stale));
    assert_eq!(desk.there.0.borrow().jobs.values().filter(|it| format!("{it:?}").contains("WriteSpecWork")).count(), 1, "only the winning save may queue WriteSpecWork");

    // Finish the winning write and verify disk matches the committed approved text.
    desk.works("WriteSpecWork");
    let won = extract_answer::<ServiceSave>(id1, desk.reads(window.link)).expect("first save completes").unwrap();
    assert_eq!(won.hash, spec_hash(spec_v1, &place("/bin/cat")));
    assert_eq!(disk(&desk).get(&spec_path).as_deref(), Some(spec_v1.as_bytes()), "rejected save must not overwrite disk");

    // Lock was cleanly released: a follow-up save with the new hash succeeds.
    assert!(save(&mut desk, &mut window, spec_v2, Some(initial.service.clone()), Some(won.hash)).is_ok());

    // Write failure cleanly releases the in-flight reservation via `given_up`.
    disk(&desk).mode(&spec_path, 0o444);
    let fail_res = save(&mut desk, &mut window, spec_v1, Some(initial.service.clone()), None);
    assert_eq!(fail_res.unwrap_err().code(), ErrorCode::NoAccess);
    assert!(desk.model()[Services].saving.get(&initial.service).is_none(), "failed write must release saving lock");
    disk(&desk).mode(&spec_path, 0o600);
    assert!(save(&mut desk, &mut window, spec_v1, Some(initial.service), None).is_ok());

    // 2. Two concurrent creates competing for the same port: loser must not write an orphaned file.
    let alpha = "name = \"Alpha\"\nargv = [\"/bin/cat\"]\nports = [19100]\nstart = \"manual\"\n";
    let beta = "name = \"Beta\"\nargv = [\"/bin/cat\"]\nports = [19100]\nstart = \"manual\"\n";
    let r_a = window.request(ServiceSave { toml: Text::new(alpha).unwrap(), service: None, hash: None });
    let r_b = paired.request(ServiceSave { toml: Text::new(beta).unwrap(), service: None, hash: None });
    let (id_a, id_b) = (r_a.id, r_b.id);
    desk.says(&window, &ClientMessage::Command(r_a));
    desk.says(&paired, &ClientMessage::Command(r_b));
    desk.works("ResolveForSave");
    desk.works("ResolveForSave");
    let beta_res = extract_answer::<ServiceSave>(id_b, desk.reads(paired.link)).expect("port-conflicting concurrent create must be refused before write");
    assert_eq!(beta_res.unwrap_err().code(), ErrorCode::AlreadyExists);
    desk.works("WriteSpecWork");
    assert!(extract_answer::<ServiceSave>(id_a, desk.reads(window.link)).unwrap().is_ok());
    assert!(disk(&desk).get(format!("{}/services/alpha/service.toml", data_dir(&desk))).is_some());
    assert_eq!(disk(&desk).get(format!("{}/services/beta/service.toml", data_dir(&desk))), None, "losing create must not leave an orphaned file on disk");

    // 3. Two concurrent creates competing for the last SERVICES_MAX slot: loser must not write an orphaned file.
    let current = desk.model()[Services].services.len();
    for i in current..(SERVICES_MAX - 1) {
        let toml = format!("name = \"Fill {i}\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n");
        save(&mut desk, &mut window, &toml, None, None).unwrap();
    }
    let last_a = "name = \"Last A\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    let last_b = "name = \"Last B\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    let ra = window.request(ServiceSave { toml: Text::new(last_a).unwrap(), service: None, hash: None });
    let rb = paired.request(ServiceSave { toml: Text::new(last_b).unwrap(), service: None, hash: None });
    let (ida, idb) = (ra.id, rb.id);
    desk.says(&window, &ClientMessage::Command(ra));
    desk.says(&paired, &ClientMessage::Command(rb));
    desk.works("ResolveForSave");
    desk.works("ResolveForSave");
    let overflow = extract_answer::<ServiceSave>(idb, desk.reads(paired.link)).expect("slot-conflicting concurrent create must be refused before write");
    assert_eq!(overflow.unwrap_err().code(), ErrorCode::NoRoom);
    desk.works("WriteSpecWork");
    assert!(extract_answer::<ServiceSave>(ida, desk.reads(window.link)).unwrap().is_ok());
    assert_eq!(disk(&desk).get(format!("{}/services/last-b/service.toml", data_dir(&desk))), None, "losing overflow create must not leave an orphaned file on disk");
}

#[test]
fn delayed_service_list_cannot_restore_obsolete_disk_observation() {
    let (mut desk, mut window) = a_desk();
    let saved = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();
    let spec_path = format!("{}/services/web-server/service.toml", data_dir(&desk));

    // External edit on disk, then window starts a service.list(id) read.
    let stale_edit = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-old\"]\nports = [18787]\nstart = \"manual\"\n";
    disk(&desk).put(&spec_path, stale_edit);
    let list_req = window.request(ServiceList { service: Some(saved.service.clone()) });
    let list_id = list_req.id;
    desk.says(&window, &ClientMessage::Command(list_req));
    assert!(desk.is_at_work("ReadSpecWork"));

    // Meanwhile, a save commits a newer spec cleanly.
    let newer = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-new\"]\nports = [18787]\nstart = \"manual\"\n";
    let mut paired = desk.pairs(testing::a_machine()).unwrap();
    let save_req = paired.request(ServiceSave { toml: Text::new(newer).unwrap(), service: Some(saved.service.clone()), hash: Some(saved.hash) });
    let save_id = save_req.id;
    desk.says(&paired, &ClientMessage::Command(save_req));
    desk.works("ResolveForSave");
    desk.works("WriteSpecWork");
    assert!(extract_answer::<ServiceSave>(save_id, desk.reads(paired.link)).unwrap().is_ok());

    // Simulate the earlier ReadSpecWork completing late with the pre-save `stale_edit` bytes.
    disk(&desk).put(&spec_path, stale_edit);
    desk.works("ReadSpecWork");
    let delayed = extract_answer::<ServiceList>(list_id, desk.reads(window.link)).unwrap().unwrap();
    assert!(!delayed.services[0].changed, "delayed list read must not resurrect stale changed observation");
    assert_eq!(delayed.services[0].status, ServiceStatus::Stopped);
    assert_eq!(delayed.text.unwrap().file, None);
    assert_eq!(desk.model()[Services].observed.get(&saved.service), None, "observed state must stay clean after delayed read");

    // Overlapping list reads: list1 starts before list2, list2 completes first with `edit_b`,
    // then delayed list1 completes with `edit_a` -> observed must retain newer `edit_b`.
    let edit_a = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-a\"]\nports = [18787]\nstart = \"manual\"\n";
    let edit_b = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-b\"]\nports = [18787]\nstart = \"manual\"\n";
    let l1 = window.request(ServiceList { service: Some(saved.service.clone()) });
    let l2 = paired.request(ServiceList { service: Some(saved.service.clone()) });
    let (l1_id, l2_id) = (l1.id, l2.id);
    desk.says(&window, &ClientMessage::Command(l1));
    desk.says(&paired, &ClientMessage::Command(l2));
    // Run the second ReadSpecWork (higher slot generation) first with `edit_b`.
    let slots: Vec<_> = desk.there.0.borrow().jobs.keys().copied().collect();
    assert_eq!(slots.len(), 2);
    disk(&desk).put(&spec_path, edit_b);
    desk.works_in(slots[1], false);
    let r2 = extract_answer::<ServiceList>(l2_id, desk.reads(paired.link)).unwrap().unwrap();
    assert_eq!(r2.text.unwrap().file.as_ref().map(|t| t.as_str()), Some(edit_b));
    // Now run the earlier ReadSpecWork with older `edit_a`: must NOT overwrite `edit_b`!
    disk(&desk).put(&spec_path, edit_a);
    desk.works_in(slots[0], false);
    let r1 = extract_answer::<ServiceList>(l1_id, desk.reads(window.link)).unwrap().unwrap();
    assert_eq!(r1.text.unwrap().file.as_ref().map(|t| t.as_str()), Some(edit_b));
    assert_eq!(desk.model()[Services].observed.get(&saved.service).unwrap().file.as_deref(), Some(edit_b));
}

#[test]
fn missing_placement_fails_closed_and_update_preserves_sandbox_placement() {
    let (mut desk, mut window) = a_desk();
    let _ = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();

    let no_place_toml = "name = \"No Place\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    let no_place_hash = spec_hash(no_place_toml, &place("/bin/cat"));
    let missing_placement_row = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "no-place",
        "approved": { "toml": no_place_toml, "program": "/bin/cat", "hash": no_place_hash, "approved_at": 0 },
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();

    let sandbox = Placement::Sandbox(SandboxId::new(7));
    let boxed_toml = "name = \"Boxed\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    let boxed_hash = spec_hash(boxed_toml, &place("/bin/cat"));
    let boxed_row = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "boxed",
        "approved": { "toml": boxed_toml, "program": "/bin/cat", "hash": boxed_hash, "approved_at": 0 },
        "placement": sandbox,
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();

    let pbox_toml = "name = \"Plugin Boxed\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    let pbox_hash = spec_hash(pbox_toml, &place("/bin/cat"));
    let pbox_row = serde_json::json!({
        "owner": { "kind": "plugin", "plugin": "docs" },
        "slug": "pbox",
        "approved": { "toml": pbox_toml, "program": "/bin/cat", "hash": pbox_hash, "approved_at": 0 },
        "placement": sandbox,
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();

    {
        let mut world = desk.there.0.borrow_mut();
        world.store.insert(("services".into(), "\"u/no-place\"".into()), missing_placement_row);
        world.store.insert(("services".into(), "\"u/boxed\"".into()), boxed_row);
        world.store.insert(("services".into(), "\"p/docs/pbox\"".into()), pbox_row);
    }

    desk.restart(Ends::Killed);
    let mut window2 = desk.window();

    // Missing `placement` must stay unread (never default to Placement::Host).
    let no_place_id = user_id("no-place").unwrap();
    assert_eq!(list(&mut desk, &mut window2, Some(no_place_id)).unwrap_err().code(), ErrorCode::CoreOutdated);

    // Updating a sandbox-placed user service must preserve `Placement::Sandbox`, never replace it with `Host`.
    let boxed_id = user_id("boxed").unwrap();
    let boxed_updated = "name = \"Boxed\"\nargv = [\"/bin/cat\", \"-u\"]\nstart = \"manual\"\n";
    save(&mut desk, &mut window2, boxed_updated, Some(boxed_id.clone()), Some(boxed_hash)).unwrap();
    let after = list(&mut desk, &mut window2, Some(boxed_id)).unwrap();
    assert_eq!(after.services[0].placement, sandbox, "user service update must preserve Placement::Sandbox");

    // Updating a sandbox-placed plugin service via `approve_plugin_service` must also preserve `Placement::Sandbox`.
    let plugin = PluginId::named("docs").unwrap();
    let pbox_updated = "name = \"Plugin Boxed\"\nargv = [\"/bin/cat\", \"-u\"]\nstart = \"manual\"\n";
    let pbox_id = desk.tries(|cx| approve_plugin_service(cx, plugin, "pbox", pbox_updated.into(), place("/bin/cat"))).unwrap();
    assert_eq!(desk.model()[Services].services.get(&pbox_id).unwrap().placement, sandbox, "plugin update must preserve Placement::Sandbox");
}

#[test]
fn key_identity_mismatch_and_conflicting_readable_records_become_unread_without_panic() {
    let (mut desk, mut window) = a_desk();
    let ok_svc = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();

    let clean_toml = "name = \"Api\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    let clean_hash = spec_hash(clean_toml, &place("/bin/cat"));
    // Stored under key "u/web" while body says slug "api" -> key/identity mismatch!
    let slug_mismatch = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "api",
        "approved": { "toml": clean_toml, "program": "/bin/cat", "hash": clean_hash, "approved_at": 0 },
        "placement": "host",
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();
    // Stored under key "u/fake-plugin" while body says plugin owner -> scope mismatch!
    let owner_mismatch = serde_json::json!({
        "owner": { "kind": "plugin", "plugin": "docs" },
        "slug": "fake-plugin",
        "approved": { "toml": clean_toml, "program": "/bin/cat", "hash": clean_hash, "approved_at": 0 },
        "placement": "host",
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();
    // Two otherwise readable rows declaring the same port 19200 -> conflict quarantined to unread without panic!
    let dup_toml = "name = \"Dup\"\nargv = [\"/bin/cat\"]\nports = [19200]\nstart = \"manual\"\n";
    let dup_hash = spec_hash(dup_toml, &place("/bin/cat"));
    let dup_a = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "dup-a",
        "approved": { "toml": dup_toml, "program": "/bin/cat", "hash": dup_hash, "approved_at": 0 },
        "placement": "host",
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();
    let dup_b = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "dup-b",
        "approved": { "toml": dup_toml, "program": "/bin/cat", "hash": dup_hash, "approved_at": 0 },
        "placement": "host",
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();

    {
        let mut world = desk.there.0.borrow_mut();
        world.store.insert(("services".into(), "\"u/web\"".into()), slug_mismatch.clone());
        world.store.insert(("services".into(), "\"u/fake-plugin\"".into()), owner_mismatch.clone());
        world.store.insert(("services".into(), "\"u/dup-a\"".into()), dup_a.clone());
        world.store.insert(("services".into(), "\"u/dup-b\"".into()), dup_b.clone());
    }

    // Must not panic in `check()`; healthy service stays readable while mismatched & conflicting rows fail closed.
    desk.restart(Ends::Killed);
    let mut window2 = desk.window();
    let listed = list(&mut desk, &mut window2, None).unwrap();
    assert_eq!(listed.services.len(), 1);
    assert_eq!(listed.services[0].service, ok_svc.service);

    for bad in ["u/web", "u/fake-plugin", "u/dup-a", "u/dup-b"] {
        let id = ServiceId::named(bad).unwrap();
        assert_eq!(list(&mut desk, &mut window2, Some(id.clone())).unwrap_err().code(), ErrorCode::CoreOutdated, "{bad} must be unread");
        assert_eq!(save(&mut desk, &mut window2, WEB_SPEC, Some(id), None).unwrap_err().code(), ErrorCode::CoreOutdated);
    }
    // Untouched in underlying store (never deleted on quarantine).
    let world = desk.there.0.borrow();
    assert_eq!(world.store.get(&("services".into(), "\"u/web\"".into())).map(String::as_str), Some(slug_mismatch.as_str()));
    assert_eq!(world.store.get(&("services".into(), "\"u/dup-a\"".into())).map(String::as_str), Some(dup_a.as_str()));
}

#[test]
fn unread_records_still_reserve_ports() {
    let (mut desk, _window) = a_desk();
    // Future-version service with unknown key `env = "A=1"` AND declared port 19300.
    let future_toml = "name = \"Future Port\"\nargv = [\"/bin/cat\"]\nports = [19300]\nenv = \"A=1\"\n";
    let future_hash = spec_hash(future_toml, &place("/bin/cat"));
    let future_row = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "future-port",
        "approved": { "toml": future_toml, "program": "/bin/cat", "hash": future_hash, "approved_at": 0 },
        "placement": "host",
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();
    {
        let mut world = desk.there.0.borrow_mut();
        world.store.insert(("services".into(), "\"u/future-port\"".into()), future_row);
    }

    desk.restart(Ends::Killed);
    let mut window2 = desk.window();
    let future_id = user_id("future-port").unwrap();
    assert_eq!(reserved_ports(desk.model()).get(&19300), Some(&future_id));

    // A new user service or plugin service claiming port 19300 must be refused!
    let dup = "name = \"Stealer\"\nargv = [\"/bin/cat\"]\nports = [19300]\nstart = \"manual\"\n";
    assert_eq!(save(&mut desk, &mut window2, dup, None, None).unwrap_err().code(), ErrorCode::AlreadyExists);
    let plugin = PluginId::named("docs").unwrap();
    let p_err = desk.tries(|cx| approve_plugin_service(cx, plugin, "stealer", dup.into(), place("/bin/cat"))).unwrap_err();
    assert_eq!(p_err.code(), ErrorCode::AlreadyExists);

    // Declaring a non-overlapping port still succeeds.
    let other_port = "name = \"Clean Port\"\nargv = [\"/bin/cat\"]\nports = [19301]\nstart = \"manual\"\n";
    assert!(save(&mut desk, &mut window2, other_port, None, None).is_ok());

    // An opaque unread row whose ports cannot be parsed fails closed on ANY port declaration (while portless services still work).
    {
        let mut world = desk.there.0.borrow_mut();
        world.store.insert(("services".into(), "\"u/opaque\"".into()), r#"{"schema_v99":true}"#.into());
    }
    desk.restart(Ends::Killed);
    let mut window3 = desk.window();
    let any_port = "name = \"Any Port\"\nargv = [\"/bin/cat\"]\nports = [19302]\nstart = \"manual\"\n";
    assert_eq!(save(&mut desk, &mut window3, any_port, None, None).unwrap_err().code(), ErrorCode::CoreOutdated);
    let no_port = "name = \"No Port\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    assert!(save(&mut desk, &mut window3, no_port, None, None).is_ok());
}

#[test]
fn updating_readable_record_preserves_unknown_persisted_fields() {
    let (mut desk, mut window) = a_desk();
    let saved = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();

    // Add unknown persisted fields on Record, Approved, AND both Owner variants (User + Plugin), then restart.
    let plugin = PluginId::named("docs").unwrap();
    let plugin_toml = "name = \"Plugin Web\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    let plugin_id = desk.tries(|cx| approve_plugin_service(cx, plugin.clone(), "pweb", plugin_toml.into(), place("/bin/cat"))).unwrap();

    {
        let mut world = desk.there.0.borrow_mut();
        let user_key = ("services".into(), "\"u/web-server\"".into());
        let mut val: serde_json::Value = serde_json::from_str(world.store.get(&user_key).unwrap()).unwrap();
        val.as_object_mut().unwrap().insert("future_flag".into(), serde_json::json!(true));
        val.as_object_mut().unwrap().insert("future_meta".into(), serde_json::json!({ "tier": 2 }));
        val["approved"].as_object_mut().unwrap().insert("future_sig".into(), serde_json::json!("sig-v9"));
        val["owner"].as_object_mut().unwrap().insert("origin".into(), serde_json::json!("import"));
        val["owner"].as_object_mut().unwrap().insert("owner_meta".into(), serde_json::json!({ "v": 3 }));
        world.store.insert(user_key, val.to_string());

        let plugin_key = ("services".into(), format!("\"{plugin_id}\""));
        let mut pval: serde_json::Value = serde_json::from_str(world.store.get(&plugin_key).unwrap()).unwrap();
        pval.as_object_mut().unwrap().insert("future_plugin_flag".into(), serde_json::json!("keep"));
        pval["approved"].as_object_mut().unwrap().insert("future_psig".into(), serde_json::json!("psig-v4"));
        pval["owner"].as_object_mut().unwrap().insert("channel".into(), serde_json::json!("beta"));
        pval["owner"].as_object_mut().unwrap().insert("nested".into(), serde_json::json!({ "rev": 9 }));
        world.store.insert(plugin_key, pval.to_string());
    }

    desk.restart(Ends::Killed);
    let mut window2 = desk.window();
    let updated_toml = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-u\"]\nports = [18787]\nstart = \"manual\"\n";
    let updated = save(&mut desk, &mut window2, updated_toml, Some(saved.service), Some(saved.hash)).unwrap();
    assert_eq!(updated.hash, spec_hash(updated_toml, &place("/bin/cat")));

    let updated_plugin_toml = "name = \"Plugin Web\"\nargv = [\"/bin/cat\", \"-u\"]\nstart = \"manual\"\n";
    desk.tries(|cx| approve_plugin_service(cx, plugin, "pweb", updated_plugin_toml.into(), place("/bin/cat"))).unwrap();

    // Unknown fields at Record, Approved, and BOTH Owner variants must survive load -> update -> save -> restart!
    desk.restart(Ends::Killed);
    let (stored_user, stored_plugin): (serde_json::Value, serde_json::Value) = {
        let world = desk.there.0.borrow();
        let u = serde_json::from_str(world.store.get(&("services".into(), "\"u/web-server\"".into())).unwrap()).unwrap();
        let p = serde_json::from_str(world.store.get(&("services".into(), format!("\"{plugin_id}\""))).unwrap()).unwrap();
        (u, p)
    };
    assert_eq!(stored_user.get("future_flag"), Some(&serde_json::json!(true)), "top-level unknown field dropped: {stored_user}");
    assert_eq!(stored_user.get("future_meta"), Some(&serde_json::json!({ "tier": 2 })), "top-level unknown object dropped: {stored_user}");
    assert_eq!(stored_user["approved"].get("future_sig"), Some(&serde_json::json!("sig-v9")), "approved unknown field dropped: {stored_user}");
    assert_eq!(stored_user["owner"].get("origin"), Some(&serde_json::json!("import")), "user owner unknown field dropped: {stored_user}");
    assert_eq!(stored_user["owner"].get("owner_meta"), Some(&serde_json::json!({ "v": 3 })), "user owner nested field dropped: {stored_user}");

    assert_eq!(stored_plugin.get("future_plugin_flag"), Some(&serde_json::json!("keep")), "plugin top-level unknown field dropped: {stored_plugin}");
    assert_eq!(stored_plugin["approved"].get("future_psig"), Some(&serde_json::json!("psig-v4")), "plugin approved unknown field dropped: {stored_plugin}");
    assert_eq!(stored_plugin["owner"].get("channel"), Some(&serde_json::json!("beta")), "plugin owner unknown field dropped: {stored_plugin}");
    assert_eq!(stored_plugin["owner"].get("nested"), Some(&serde_json::json!({ "rev": 9 })), "plugin owner nested field dropped: {stored_plugin}");
}

#[test]
fn save_tightens_existing_dir_and_file_permissions_to_0700_and_0600_without_touching_hard_links() {
    let (mut desk, mut window) = a_desk();
    let files = disk(&desk);
    let root = format!("{}/services", data_dir(&desk));
    let svc_dir = format!("{root}/web-server");
    let spec_file = format!("{svc_dir}/service.toml");
    let sibling_file = format!("{HOME}/hardlink-sibling.toml");

    // Pre-create `<data>/services` with overly permissive 0755 mode, then create service.
    files.folder(&root);
    files.mode(&root, 0o755);
    let created = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();
    assert_eq!(files.about(&root).unwrap().mode & 0o777, 0o700, "existing services root dir must be tightened to 0700");
    assert_eq!(files.about(&svc_dir).unwrap().mode & 0o777, 0o700, "service dir must be 0700");
    assert_eq!(files.about(&spec_file).unwrap().mode & 0o777, 0o600, "new service.toml must be 0600");

    // Loosen existing dirs to 0755, service.toml to 0644, and add a hard-linked sibling; update must replace with 0600 while leaving sibling 0644!
    files.mode(&root, 0o755);
    files.mode(&svc_dir, 0o755);
    files.mode(&spec_file, 0o644);
    files.name(&spec_file, &sibling_file);
    let updated_toml = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-u\"]\nports = [18787]\nstart = \"manual\"\n";
    let updated = save(&mut desk, &mut window, updated_toml, Some(created.service.clone()), Some(created.hash)).unwrap();
    assert_eq!(files.about(&root).unwrap().mode & 0o777, 0o700, "reused services root dir must be tightened to 0700 on update");
    assert_eq!(files.about(&svc_dir).unwrap().mode & 0o777, 0o700, "reused service dir must be tightened to 0700 on update");
    assert_eq!(files.about(&spec_file).unwrap().mode & 0o777, 0o600, "overwritten service.toml must be tightened to 0600");
    assert_eq!(files.about(&sibling_file).unwrap().mode & 0o777, 0o644, "hard-linked sibling must keep 0644 after successful replacement");
    assert_eq!(files.get(&sibling_file).as_deref(), Some(WEB_SPEC.as_bytes()));

    // Failed replacement (stale disk edit) must ALSO leave a hard-linked 0644 sibling unchanged.
    let sibling_fail = format!("{HOME}/hardlink-fail.toml");
    files.mode(&spec_file, 0o644);
    files.name(&spec_file, &sibling_fail);
    let fail_req = window.request(ServiceSave { toml: Text::new(WEB_SPEC).unwrap(), service: Some(created.service), hash: Some(updated.hash) });
    let fail_id = fail_req.id;
    desk.says(&window, &ClientMessage::Command(fail_req));
    desk.works("ResolveForSave");
    files.put(&spec_file, "name = \"External\"\nargv = [\"/bin/cat\"]\n");
    desk.works("WriteSpecWork");
    assert_eq!(extract_answer::<ServiceSave>(fail_id, desk.reads(window.link)).unwrap().unwrap_err().code(), ErrorCode::Stale);
    assert_eq!(files.about(&sibling_fail).unwrap().mode & 0o777, 0o644, "hard-linked sibling must keep 0644 after failed replacement");

    // Also verify real OS filesystem permissions and hard-link preservation via `Acts<System, _>` (`disk::real`).
    use std::os::unix::fs::PermissionsExt as _;
    let tmp = tempfile::tempdir().unwrap();
    let real_data = tmp.path().join("data");
    let real_root = real_data.join("services");
    let real_svc = real_root.join("web-server");
    let real_spec = real_svc.join("service.toml");
    let real_sibling = tmp.path().join("sibling.toml");
    std::fs::create_dir_all(&real_svc).unwrap();
    std::fs::write(&real_spec, WEB_SPEC).unwrap();
    std::fs::set_permissions(&real_root, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&real_svc, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&real_spec, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::hard_link(&real_spec, &real_sibling).unwrap();

    let steps = testing::disk::Steps::default();
    let mut real_files = testing::disk::real(tmp.path(), &steps);
    let data_place = place(real_data.to_str().unwrap());
    let base = capture_spec_image(&mut real_files, &data_place, "web-server").unwrap();
    write_spec_file(&mut real_files, &data_place, "web-server", updated_toml.as_bytes(), &base).unwrap();
    assert_eq!(std::fs::metadata(&real_root).unwrap().permissions().mode() & 0o777, 0o700, "real OS services dir must be 0700");
    assert_eq!(std::fs::metadata(&real_svc).unwrap().permissions().mode() & 0o777, 0o700, "real OS service dir must be 0700");
    assert_eq!(std::fs::metadata(&real_spec).unwrap().permissions().mode() & 0o777, 0o600, "real OS service.toml must be 0600");
    assert_eq!(std::fs::metadata(&real_sibling).unwrap().permissions().mode() & 0o777, 0o644, "real OS hard-linked sibling must remain 0644");
    assert_eq!(std::fs::read_to_string(&real_sibling).unwrap(), WEB_SPEC);

    // Real OS failed replacement (stale) also leaves hard-linked 0644 sibling untouched.
    let real_sibling2 = tmp.path().join("sibling2.toml");
    std::fs::set_permissions(&real_spec, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::hard_link(&real_spec, &real_sibling2).unwrap();
    let base2 = capture_spec_image(&mut real_files, &data_place, "web-server").unwrap();
    std::fs::write(&real_spec, "name = \"Intervened\"\nargv = [\"/bin/cat\"]\n").unwrap();
    assert_eq!(write_spec_file(&mut real_files, &data_place, "web-server", WEB_SPEC.as_bytes(), &base2).unwrap_err().code(), ErrorCode::Stale);
    assert_eq!(std::fs::metadata(&real_sibling2).unwrap().permissions().mode() & 0o777, 0o644, "real OS hard-linked sibling must remain 0644 on failure");
}

#[test]
fn stalled_writer_past_cancel_wait_keeps_reservation_until_worker_exits_and_due_releases() {
    let (mut desk, mut window) = a_desk();
    let mut paired = desk.pairs(testing::a_machine()).unwrap();
    let initial = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();
    let spec_path = format!("{}/services/web-server/service.toml", data_dir(&desk));

    // Start an update claiming a NEW pending port (18788 != initial's 18787) and advance past ResolveForSave so WriteSpecWork is actively running on a worker.
    let spec_v1 = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-v1\"]\nports = [18788]\nstart = \"manual\"\n";
    let req1 = window.request(ServiceSave { toml: Text::new(spec_v1).unwrap(), service: Some(initial.service.clone()), hash: Some(initial.hash) });
    let id1 = req1.id;
    desk.says(&window, &ClientMessage::Command(req1));
    desk.works("ResolveForSave");
    assert!(desk.is_at_work("WriteSpecWork"));

    // Exceed WriteSpecWork's AT_MOST (30s) plus CANCEL_WAIT: engine abandons wait with Interrupted while worker still runs!
    desk.later(Duration::from_secs(30));
    desk.later(CANCEL_WAIT);
    let timed_out = extract_answer::<ServiceSave>(id1, desk.reads(window.link)).expect("timed-out save must answer");
    assert_eq!(timed_out.unwrap_err().code(), ErrorCode::Interrupted);
    assert!(desk.model()[Services].saving.get(&initial.service).is_some(), "abandoned writer must keep saving reservation while worker still runs");
    assert!(desk.model()[Services].draining.get(&initial.service).is_some(), "abandoned writer must schedule deferred cleanup in draining");

    // Advancing `due` while the worker is STILL running must NOT release the reservation.
    desk.later(Duration::from_secs(2));
    assert!(desk.model()[Services].saving.get(&initial.service).is_some(), "reservation must remain held while worker is still running");

    // Competing update for the same service is blocked with Busy; competing claim on the pending port 18788 is blocked with AlreadyExists.
    // Send directly without pumping workers so the stalled WriteSpecWork stays running throughout both refusals.
    let spec_v2 = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-v2\"]\nports = [18787]\nstart = \"manual\"\n";
    let req2 = paired.request(ServiceSave { toml: Text::new(spec_v2).unwrap(), service: Some(initial.service.clone()), hash: Some(initial.hash) });
    let id2 = req2.id;
    desk.says(&paired, &ClientMessage::Command(req2));
    assert_eq!(extract_answer::<ServiceSave>(id2, desk.reads(paired.link)).expect("competing update refused immediately").unwrap_err().code(), ErrorCode::Busy);

    let port_stealer = "name = \"Port Stealer\"\nargv = [\"/bin/cat\"]\nports = [18788]\nstart = \"manual\"\n";
    let req3 = paired.request(ServiceSave { toml: Text::new(port_stealer).unwrap(), service: None, hash: None });
    let id3 = req3.id;
    desk.says(&paired, &ClientMessage::Command(req3));
    assert_eq!(extract_answer::<ServiceSave>(id3, desk.reads(paired.link)).expect("competing port claim refused immediately").unwrap_err().code(), ErrorCode::AlreadyExists);
    assert!(desk.is_at_work("WriteSpecWork"), "stalled WriteSpecWork must still be running during competing saves");

    // Now the stalled WriteSpecWork finally completes on disk: late completion must NOT auto-approve `spec_v1`!
    desk.works("WriteSpecWork");
    assert_eq!(disk(&desk).get(&spec_path).as_deref(), Some(spec_v1.as_bytes()));
    assert_eq!(desk.model()[Services].services.get(&initial.service).unwrap().approved.hash(), initial.hash, "late completion must never infer approval");

    // Once `Services::due` runs after the worker exited, the reservation is released cleanly.
    desk.later(Duration::from_secs(2));
    assert!(desk.model()[Services].saving.get(&initial.service).is_none(), "due must release saving reservation after worker exits");
    assert!(desk.model()[Services].draining.get(&initial.service).is_none(), "due must clear draining entry after release");

    // Reviewing shows the unapproved disk text (`WaitingForReview`), and a follow-up save succeeds.
    let listed = list(&mut desk, &mut window, Some(initial.service.clone())).unwrap();
    assert!(listed.services[0].changed);
    assert_eq!(listed.services[0].status, ServiceStatus::WaitingForReview);
    assert_eq!(listed.text.unwrap().file.as_ref().map(|t| t.as_str()), Some(spec_v1));
    let committed = save(&mut desk, &mut window, spec_v2, Some(initial.service), Some(initial.hash)).unwrap();
    assert_eq!(committed.hash, spec_hash(spec_v2, &place("/bin/cat")));
    assert_eq!(disk(&desk).get(&spec_path).as_deref(), Some(spec_v2.as_bytes()));
}

#[test]
fn intervening_disk_replacement_is_rejected_against_immutable_baseline() {
    let (mut desk, mut window) = a_desk();
    let initial = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();
    let spec_path = format!("{}/services/web-server/service.toml", data_dir(&desk));

    // 1. External edit with different content between ResolveForSave and WriteSpecWork is rejected as Stale.
    let spec_v1 = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-v1\"]\nports = [18787]\nstart = \"manual\"\n";
    let req1 = window.request(ServiceSave { toml: Text::new(spec_v1).unwrap(), service: Some(initial.service.clone()), hash: Some(initial.hash) });
    let id1 = req1.id;
    desk.says(&window, &ClientMessage::Command(req1));
    desk.works("ResolveForSave");
    let external = "name = \"Web Server\"\nargv = [\"/bin/cat\", \"-external\"]\nports = [18787]\nstart = \"manual\"\n";
    disk(&desk).put_anew(&spec_path, external);
    desk.works("WriteSpecWork");
    assert_eq!(extract_answer::<ServiceSave>(id1, desk.reads(window.link)).unwrap().unwrap_err().code(), ErrorCode::Stale);
    assert_eq!(disk(&desk).get(&spec_path).as_deref(), Some(external.as_bytes()), "stale save must not overwrite intervening disk edit");
    assert!(desk.model()[Services].saving.get(&initial.service).is_none());

    // 2. Even a brand-new inode with IDENTICAL bytes between ResolveForSave and WriteSpecWork is rejected as Stale!
    let req2 = window.request(ServiceSave { toml: Text::new(spec_v1).unwrap(), service: Some(initial.service.clone()), hash: Some(initial.hash) });
    let id2 = req2.id;
    desk.says(&window, &ClientMessage::Command(req2));
    desk.works("ResolveForSave");
    disk(&desk).put_anew(&spec_path, external);
    desk.works("WriteSpecWork");
    assert_eq!(extract_answer::<ServiceSave>(id2, desk.reads(window.link)).unwrap().unwrap_err().code(), ErrorCode::Stale);

    // 3. Fresh create where another actor creates `service.toml` between ResolveForSave and WriteSpecWork is rejected as Stale.
    let fresh_spec = "name = \"Fresh\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    let req3 = window.request(ServiceSave { toml: Text::new(fresh_spec).unwrap(), service: None, hash: None });
    let id3 = req3.id;
    desk.says(&window, &ClientMessage::Command(req3));
    desk.works("ResolveForSave");
    let fresh_path = format!("{}/services/fresh/service.toml", data_dir(&desk));
    disk(&desk).put(&fresh_path, "preexisting = true\n");
    desk.works("WriteSpecWork");
    assert_eq!(extract_answer::<ServiceSave>(id3, desk.reads(window.link)).unwrap().unwrap_err().code(), ErrorCode::Stale);
    assert_eq!(disk(&desk).get(&fresh_path).as_deref(), Some(b"preexisting = true\n".as_slice()));
}

#[test]
fn overlong_composed_plugin_id_is_quarantined_unread_without_panic() {
    let (mut desk, mut window) = a_desk();
    let ok_svc = save(&mut desk, &mut window, WEB_SPEC, None, None).unwrap();

    // Valid 128-byte PluginId + valid slug "web" => composed "p/<128>/web" (134 bytes > ID_BYTES_MAX = 128).
    let long_plugin = "a".repeat(ID_BYTES_MAX);
    assert!(PluginId::named(&long_plugin).is_ok());
    let clean_toml = "name = \"Overlong\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    let clean_hash = spec_hash(clean_toml, &place("/bin/cat"));
    let overlong_row = serde_json::json!({
        "owner": { "kind": "plugin", "plugin": long_plugin },
        "slug": "web",
        "approved": { "toml": clean_toml, "program": "/bin/cat", "hash": clean_hash, "approved_at": 0 },
        "placement": "host",
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();
    {
        let mut world = desk.there.0.borrow_mut();
        world.store.insert(("services".into(), "\"p/short/web\"".into()), overlong_row.clone());
    }

    // Must quarantine into unread on restart without panicking in startup or check().
    desk.restart(Ends::Killed);
    let mut window2 = desk.window();
    let listed = list(&mut desk, &mut window2, None).unwrap();
    assert_eq!(listed.services.len(), 1);
    assert_eq!(listed.services[0].service, ok_svc.service);
    let bad_id = ServiceId::named("p/short/web").unwrap();
    assert_eq!(list(&mut desk, &mut window2, Some(bad_id)).unwrap_err().code(), ErrorCode::CoreOutdated);
    assert_eq!(desk.there.0.borrow().store.get(&("services".into(), "\"p/short/web\"".into())).map(String::as_str), Some(overlong_row.as_str()));
}

#[test]
fn unread_service_port_conflict_uses_constant_label_and_never_leaks_secrets() {
    let (mut desk, _window) = a_desk();
    let secret_val = ["tok", "Unread", "Secret77"].concat();
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh"), ("API_KEY", &secret_val)]);

    // Future-version unread service whose `name` contains an env secret AND declares port 19350.
    let future_toml = format!("name = \"Billing {secret_val}\"\nargv = [\"/bin/cat\"]\nports = [19350]\npass_env = [\"API_KEY\"]\nenv = \"FUTURE=1\"\n");
    let future_hash = spec_hash(&future_toml, &place("/bin/cat"));
    let future_row = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "secret-unread",
        "approved": { "toml": future_toml, "program": "/bin/cat", "hash": future_hash, "approved_at": 0 },
        "placement": "host",
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();

    // Unread service with an unparseable key format whose `name` ALSO contains the secret and declares port 19351.
    let key_future_toml = format!("name = \"Keyed {secret_val}\"\nargv = [\"/bin/cat\"]\nports = [19351]\npass_env = [\"API_KEY\"]\nenv = \"FUTURE=1\"\n");
    let key_future_hash = spec_hash(&key_future_toml, &place("/bin/cat"));
    let key_future_row = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "key-future",
        "approved": { "toml": key_future_toml, "program": "/bin/cat", "hash": key_future_hash, "approved_at": 0 },
        "placement": "host",
        "stopped_by_user": false,
        "restarts": 0
    })
    .to_string();

    {
        let mut world = desk.there.0.borrow_mut();
        world.store.insert(("services".into(), "\"u/secret-unread\"".into()), future_row);
        world.store.insert(("services".into(), "\"future key with spaces\"".into()), key_future_row);
    }

    desk.restart(Ends::Killed);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh"), ("API_KEY", &secret_val)]);
    let mut window2 = desk.window();

    // `port_conflict` query itself returns constant `"an unread service"` and never the spec name or secret.
    let conflict = port_conflict(desk.model(), None, &[19350]).expect("must detect unread port conflict");
    assert_eq!(conflict.owner_name.as_str(), "an unread service");

    // Both user save and plugin approval refuse port 19350 with `"an unread service"` and ZERO secret/name leakage.
    let claim_19350 = "name = \"Stealer\"\nargv = [\"/bin/cat\"]\nports = [19350]\nstart = \"manual\"\n";
    let err = save(&mut desk, &mut window2, claim_19350, None, None).unwrap_err();
    assert_eq!(err.code(), ErrorCode::AlreadyExists);
    assert!(err.message().contains("an unread service"), "{}", err.message());
    assert!(!err.message().contains(&secret_val) && !err.message().contains("Billing"), "secret/name leaked: {}", err.message());

    let plugin = PluginId::named("docs").unwrap();
    let perr = desk.tries(|cx| approve_plugin_service(cx, plugin, "stealer", claim_19350.into(), place("/bin/cat"))).unwrap_err();
    assert_eq!(perr.code(), ErrorCode::AlreadyExists);
    assert!(perr.message().contains("an unread service"), "{}", perr.message());
    assert!(!perr.message().contains(&secret_val) && !perr.message().contains("Billing"), "secret/name leaked: {}", perr.message());

    // Unparseable-key unread row claiming port 19351 also refuses with `"an unread service"` and ZERO secret/name leakage.
    let claim_19351 = "name = \"Stealer 2\"\nargv = [\"/bin/cat\"]\nports = [19351]\nstart = \"manual\"\n";
    let err2 = save(&mut desk, &mut window2, claim_19351, None, None).unwrap_err();
    assert_eq!(err2.code(), ErrorCode::AlreadyExists);
    assert!(err2.message().contains("an unread service"), "{}", err2.message());
    assert!(!err2.message().contains(&secret_val) && !err2.message().contains("Keyed"), "secret/name leaked: {}", err2.message());
}

#[test]
fn startup_overflow_beyond_services_max_quarantines_excess_unread_cleanly() {
    let (mut desk, _window) = a_desk();
    let mut overflow_raw = String::new();
    {
        let mut world = desk.there.0.borrow_mut();
        for i in 0..=SERVICES_MAX {
            let slug = format!("svc-{i:02}");
            let toml = format!("name = \"Service {i:02}\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n");
            let hash = spec_hash(&toml, &place("/bin/cat"));
            let row = serde_json::json!({
                "owner": { "kind": "user" },
                "slug": slug,
                "approved": { "toml": toml, "program": "/bin/cat", "hash": hash, "approved_at": 0 },
                "placement": "host",
                "stopped_by_user": false,
                "restarts": 0
            })
            .to_string();
            if i == SERVICES_MAX {
                overflow_raw = row.clone();
            }
            world.store.insert(("services".into(), format!("\"u/{slug}\"")), row);
        }
    }

    // Must not panic in `check()`; first SERVICES_MAX load cleanly and the excess row is quarantined unread.
    desk.restart(Ends::Killed);
    let mut window2 = desk.window();
    assert_eq!(desk.model()[Services].services.len(), SERVICES_MAX);
    assert_eq!(desk.model()[Services].services.unread().count(), 1);
    let listed = list(&mut desk, &mut window2, None).unwrap();
    assert_eq!(listed.services.len(), SERVICES_MAX);

    let excess_slug = format!("svc-{SERVICES_MAX:02}");
    let excess_id = user_id(&excess_slug).unwrap();
    assert_eq!(list(&mut desk, &mut window2, Some(excess_id.clone())).unwrap_err().code(), ErrorCode::CoreOutdated);
    assert_eq!(save(&mut desk, &mut window2, WEB_SPEC, Some(excess_id), None).unwrap_err().code(), ErrorCode::CoreOutdated);
    assert_eq!(desk.there.0.borrow().store.get(&("services".into(), format!("\"u/{excess_slug}\""))).map(String::as_str), Some(overflow_raw.as_str()));

    // Creating any new service is refused with NoRoom while at or above SERVICES_MAX.
    let extra = "name = \"Extra\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    assert_eq!(save(&mut desk, &mut window2, extra, None, None).unwrap_err().code(), ErrorCode::NoRoom);
}
