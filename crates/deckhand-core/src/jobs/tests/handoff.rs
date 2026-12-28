//! J4 tests: handoff bounds/secrets/empty-lists/caps, reservation & single delivery & acceptance,
//! 120s/stop provisional-session cleanup (never closing delivered or user-touched sessions),
//! exclusive clone publication & separate failure budget, all 5 remaining commands
//! (`JobRuns`, `JobReport`, `JobFollowUp`, `JobMarkRead`, `JobOpen`), `last_opened` preservation,
//! `job.finished` + bell/unread rules, and 100-run / 30-day retention preserving current-month spending.

use std::time::Duration;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    agent::{Fact, Integration, IntegrationAbility},
    caller::Caller,
    command::{
        agents::AgentReport,
        automation::{HandoffStatus, JobFollowUp, JobMarkRead, JobOpen, JobPart, JobPause, JobReport, JobRuns, JobStop, RunStatus},
        desk::{Done, ProjectSelect, TabFocus},
    },
    error::ErrorCode,
    hello::{Client, IntegrationHello},
    id::{AgentId, RunId},
    message::{Answer, CallWhat, ClientMessage, CoreMessage, EventsSubscribe, Final, Happened, NewsSeen, WithReply},
    number::{Count, Positive},
    text::{Line, Secret, Wall},
    view::ViewName,
    which::{OneJob, OrAll},
};

use super::{
    super::{
        Jobs, Secrets, charge,
        handoff::{CLONE_FAILURES_MAX, HANDOFF_INPUT_BYTES_MAX, ParseOutcome, parse_input},
        state::{self, HANDOFF_ITEMS_MAX, HANDOFF_SESSIONS_DEFAULT, HANDOFF_SESSIONS_MAX, Phase},
    },
    SECRET,
    desk::{Room, id, place},
};
use crate::{
    engine::{
        io::Peer,
        testing::{Someone, always, program},
        tokens::{self, Gets, Token},
    },
    sessions::Sessions,
    views::See,
    workspace::{
        self,
        testing::{files, projects},
    },
};

const LOOK: Duration = Duration::from_secs(11);

/// Attaches the scripted holder and installs fake executables so `sessions::open_handoff` launches cleanly.
fn with_handoff_env() -> Room {
    let mut room = Room::with_pi();
    room.desk.attaches();
    files(&room.desk).put("/bin/pi", "");
    files(&room.desk).mode("/bin/pi", 0o755);
    room.desk.does(|cx| workspace::holds(cx, [(workspace::Held::Chats, place("/home/ada/chats"))]));
    files(&room.desk).folder("/w/repo-a");
    files(&room.desk).folder("/w/repo-b");
    files(&room.desk).folder("/w/repo-c");
    room
}

/// Pumps all pending background workers (including harness `Looks` / `Prepare` and job file workers).
fn drain_all_work(room: &mut Room) {
    for _ in 0..80 {
        let slot = room.desk.there.0.borrow().jobs.keys().next().copied();
        let Some(slot) = slot else { break };
        room.desk.works_in(slot, false);
    }
    room.passes(Duration::from_millis(10));
}

fn spawn_and_start(room: &mut Room) -> ChildKey {
    drain_all_work(room);
    let mut started = None;
    room.desk.holder(|h| {
        let mut out = h.reads_all();
        if let Some(&key) = h.starting().first() {
            out.push(h.starts(key));
            started = Some(key);
        }
        out
    });
    drain_all_work(room);
    started.expect("expected spawned child")
}

fn send_stdout(room: &mut Room, child: ChildKey, data: &[u8]) {
    room.desk.holder(|h| {
        h.prints(child, data);
        let mut frames = h.sends(child);
        frames.extend(h.reads_all());
        frames
    });
    drain_all_work(room);
}

fn exit_child(room: &mut Room, child: ChildKey, code: Option<i32>) {
    room.desk.holder(|h| {
        let mut frames = vec![h.ends(child, code)];
        frames.extend(h.reads_all());
        frames
    });
    drain_all_work(room);
    room.desk.holder(|h| h.reads_all());
    drain_all_work(room);
}

fn start_all_holder_children(room: &mut Room) {
    drain_all_work(room);
    room.desk.holder(|h| {
        let mut out = h.reads_all();
        for key in h.starting() {
            out.push(h.starts(key));
        }
        out
    });
    drain_all_work(room);
}

/// Connects an integration link for `agent`, reports it idle, and returns the link.
fn connect_idle_integration(room: &mut Room, agent: AgentId) -> Someone {
    let mut token: Option<Secret> = None;
    let pid = program(205);
    room.desk.does(|cx| {
        let caller = Caller::Agent { agent, role: deckhand_protocol::caller::AgentRole::TabAgent };
        token = Some(tokens::give(cx, Token { caller, gets: Gets::Nothing, tab: None, session: None, good: always() }));
    });
    // Mark `pid` as running so token stays valid.
    let integration = Integration { harness: "pi".parse().unwrap(), version: Line::new("2").unwrap(), tools: vec![], abilities: vec![IntegrationAbility::Notices], failed: None };
    let hello = Client::Integration(IntegrationHello { token: token.unwrap(), integration });
    let mut link = room.desk.opens(Peer::Program { line: vec![pid], ours: None }, hello).unwrap();
    let now_fact: Fact = serde_json::from_value(serde_json::json!({ "fact": "now", "turn": false, "running": [], "dialogs": [] })).unwrap();
    room.desk.asks(&mut link, AgentReport { facts: vec![now_fact], conversation: None, began: None, delivery_digest: None, takes_news: None });
    drain_all_work(room);
    link
}

/// Confirms all `CoreMessage::News` delivered to `link` via `ClientMessage::NewsSeen`,
/// firing `activity::News::Shown`.
fn accept_delivered_news(room: &mut Room, link: &mut Someone) -> usize {
    let msgs = room.desk.hears(link);
    let mut max_seq = None;
    let mut count = 0;
    for msg in msgs {
        if let CoreMessage::News(news) = msg {
            for item in news.news {
                count += 1;
                max_seq = Some(max_seq.map_or(item.seq, |m: Count| m.max(item.seq)));
            }
        }
    }
    if let Some(seq) = max_seq {
        room.desk.says(link, &ClientMessage::NewsSeen(NewsSeen { seq }));
        drain_all_work(room);
    }
    count
}

#[test]
fn handoff_bounds_secret_rejection_empty_lists_and_caps() {
    let secrets = Secrets::new([SECRET]);

    // 1. Bounds: 8 MiB input rejected, > 1 MiB item rejected, > 100 items rejected/bounded.
    let huge = " ".repeat(HANDOFF_INPUT_BYTES_MAX + 1);
    assert!(matches!(parse_input(&huge, &secrets), ParseOutcome::Invalid(_)));

    let big_item = serde_json::json!([{ "key": "k1", "folder": "/w/repo-a", "blob": "x".repeat(1024 * 1024 + 16) }]).to_string();
    assert!(matches!(parse_input(&big_item, &secrets), ParseOutcome::Invalid(_)));

    let many: Vec<_> = (0..105).map(|i| serde_json::json!({ "key": format!("k{i}"), "folder": "/w/repo-a" })).collect();
    let many_json = serde_json::to_string(&many).unwrap();
    match parse_input(&many_json, &secrets) {
        ParseOutcome::Items(items) => assert!(items.len() <= HANDOFF_ITEMS_MAX),
        ParseOutcome::Invalid(_) => {}
        other => panic!("unexpected parse result for >100 items: {other:?}"),
    }

    // 2. Empty JSON list -> ParseOutcome::Empty (`Quiet` after Script, `Ok` preserving answer after Prompt!).
    assert!(matches!(parse_input("[]", &secrets), ParseOutcome::Empty));

    // 3. Secrets hidden in title & item files; secrets in key, folder, clone_url rejected per-item by `handoff::begin`!
    let titled = serde_json::json!([{ "key": "safe-k", "folder": "/w/repo-a", "title": format!("Fix {SECRET} now") }]).to_string();
    match parse_input(&titled, &secrets) {
        ParseOutcome::Items(items) => {
            let title = items[0].title.as_deref().unwrap_or("");
            assert!(!title.contains(SECRET), "secret leaked in title: {title}");
        }
        other => panic!("unexpected parse result: {other:?}"),
    }

    // End-to-end: secrets in key, folder, or clone_url are rejected per-item as Failed with secrets redacted.
    let mut sec_room = with_handoff_env();
    sec_room.has("sec-ho", "---\nid: sec-ho\nenabled: true\nschedule: manual\nfolder: /w/site\nscript_env: [GH_TOKEN]\n---\n# sec-ho\n\n## Script\n```sh\nemit\n```\n\n## Handoff\nFix {key}\n");
    sec_room.passes(LOOK);
    let r_sec = sec_room.runs_now("sec-ho").unwrap().run.unwrap();
    let c_sec = spawn_and_start(&mut sec_room);
    let bad_items = serde_json::json!([
        { "key": format!("pr-{SECRET}"), "folder": "/w/repo-a" },
        { "key": "bad-folder", "folder": format!("/w/{SECRET}") },
        { "key": "bad-url", "folder": "/w/new-repo", "clone_url": format!("https://{SECRET}@example.com/a.git") }
    ])
    .to_string();
    send_stdout(&mut sec_room, c_sec, bad_items.as_bytes());
    exit_child(&mut sec_room, c_sec, Some(0));
    let sec_run = sec_room.desk.model()[Jobs].runs.get(&r_sec).unwrap();
    assert_eq!(sec_run.handoff.len(), 3);
    for item in &sec_run.handoff {
        assert_eq!(item.status, HandoffStatus::Failed);
        assert!(!item.key.as_str().contains(SECRET), "secret leaked in rejected key: {}", item.key);
        assert!(!item.folder.as_str().contains(SECRET), "secret leaked in rejected folder: {}", item.folder);
    }

    let quoted = r#"abc\d"ef"#;
    let input = serde_json::json!({"items":[{"key":"a","folder":"/w/site","data":{"value":quoted}}]});
    let ParseOutcome::Items(items) = parse_input(&input.to_string(), &Secrets::new([quoted])) else { panic!("items expected") };
    let data: serde_json::Value = serde_json::from_str(&items[0].body).unwrap();
    assert_ne!(data["value"], quoted);
    // 4. Session cap defaults to 5 and clamps at 20 (`HANDOFF_SESSIONS_DEFAULT` / `HANDOFF_SESSIONS_MAX`).
    assert_eq!(HANDOFF_SESSIONS_DEFAULT, 5);
    assert_eq!(HANDOFF_SESSIONS_MAX, 20);
    assert_eq!(CLONE_FAILURES_MAX, 10);

    // 5. End-to-end empty agent list preserves Pi's answer as `Ok`, while empty script list ends as `Quiet`!
    let mut room = with_handoff_env();
    room.has("empty-agent", "---\nid: empty-agent\nenabled: true\nschedule: manual\nfolder: /w/site\naccess: full\n---\n# empty-agent\n\n## Prompt\nScan.\n\n## Handoff\nFix {key}\n");
    room.passes(LOOK);
    let r = room.runs_now("empty-agent").unwrap().run.unwrap();
    let c = spawn_and_start(&mut room);
    let out_file = state::run_dir(room.desk.model(), &id("empty-agent"), &r).inside("handoff.json").unwrap();
    let plan = room.desk.there.0.borrow().holder.launch(c);
    assert!(plan.argv.iter().any(|arg| arg.contains("handoff.json") && arg.contains("items")));
    let unrelated = room.desk.model()[Jobs].runs.get(&r).unwrap().steps[0].output_file.clone().unwrap();
    files(&room.desk).put(unrelated.path(), "not the handoff");
    files(&room.desk).put(out_file.path(), r#"{"items":[]}"#);
    let pi_line = serde_json::json!({
        "type": "message_end",
        "message": { "role": "assistant", "usage": { "cost": { "total": 0.01 }, "totalTokens": 10 }, "content": [{ "type": "text", "text": "Nothing needed today!" }] }
    })
    .to_string()
        + "\n";
    send_stdout(&mut room, c, pi_line.as_bytes());
    exit_child(&mut room, c, Some(0));
    let ended = room.desk.model()[Jobs].runs.get(&r).unwrap();
    assert_eq!(ended.phase.status(), Some(RunStatus::Ok));
    assert_eq!(ended.answer.as_deref(), Some("Nothing needed today!"));
}

#[test]
fn handoff_reservation_delivery_acceptance_and_provisional_cleanup() {
    let mut room = with_handoff_env();
    // User already has a selected project `/w/site` — handoff auto-adding `/w/repo-a` MUST NOT move user selection!
    let [site_proj] = projects(&mut room.desk, ["/w/site"]);
    room.window = room.desk.window();
    room.asks(ProjectSelect { project: site_proj }).unwrap();

    room.has(
        "sweep",
        "---\nid: sweep\nenabled: true\nschedule: manual\nfolder: /w/site\nscript_env: [GH_TOKEN]\n---\n# sweep\n\n## Script\n```sh\nemit\n```\n\n## Handoff\nWork on {key} using {item_file} in {folder}\n",
    );
    room.passes(LOOK);

    // Run 1: two items (repo-a delivered & accepted, repo-b untouched -> times out after 120s and closes ONLY untouched provisional session!).
    let r1 = room.runs_now("sweep").unwrap().run.unwrap();
    let s1 = spawn_and_start(&mut room);
    let payload = serde_json::json!([
        { "key": "PR-1", "folder": "/w/repo-a", "title": format!("Handle {SECRET}"), "data": format!("redact {SECRET}") },
        { "key": "PR-2", "folder": "/w/repo-b", "title": "Untouched item" }
    ])
    .to_string();
    send_stdout(&mut room, s1, payload.as_bytes());
    exit_child(&mut room, s1, Some(0));
    start_all_holder_children(&mut room);

    // User's selected project is STILL `/w/site` even though `/w/repo-a` and `/w/repo-b` were auto-added!
    assert_eq!(workspace::selected(room.desk.model(), &Caller::UserHere {}), Some(site_proj));
    let see = See { model: room.desk.model(), who: &Caller::UserHere {}, client: None };
    assert!(workspace::projects(&see).unwrap().0.values().any(|p| p.folder.as_str() == "/w/repo-a"));

    // Both provisional sessions opened; item files written with secret redacted!
    let run1 = room.desk.model()[Jobs].runs.get(&r1).unwrap().clone();
    assert_eq!(run1.handoff.len(), 2);
    let item0 = &run1.handoff[0];
    let item1 = &run1.handoff[1];
    let sess0 = item0.session.expect("item 0 session");
    let agent0 = item0.agent.expect("item 0 agent");
    let sess1 = item1.session.expect("item 1 session");
    let item_file0 = item0.item_file.as_ref().expect("item 0 file");
    let item_disk = String::from_utf8(files(&room.desk).get(item_file0.path().to_str().unwrap()).unwrap()).unwrap();
    assert!(item_disk.contains("redact "));
    assert!(!item_disk.contains(SECRET), "item file must redact secrets: {item_disk}");

    assert_eq!(room.asks(JobRuns { job: id("sweep"), limit: None }).unwrap().runs[0].opened.as_ref().unwrap()[0].session, Some(sess0));
    assert!(item0.mail.is_none(), "not linked yet");
    // Connect integration for item 0 -> idle -> handoff delivers prompt -> integration accepts -> recorded IMMEDIATELY per item!
    let mut link0 = connect_idle_integration(&mut room, agent0);
    room.passes(Duration::from_secs(1));
    room.desk.does(|cx| {
        super::super::handoff::heard_activity(cx, &crate::activity::News::Shown(agent0, vec![]));
        let unrelated = cx.new_id();
        super::super::handoff::heard_activity(cx, &crate::activity::News::MailShown(agent0, vec![unrelated]));
    });
    assert!(!room.desk.model()[Jobs].runs.get(&r1).unwrap().handoff[0].delivered);
    assert_eq!(accept_delivered_news(&mut room, &mut link0), 1, "handoff prompt must be delivered once");
    assert!(room.desk.model()[Jobs].runs.get(&r1).unwrap().handoff[0].delivered);
    assert!(!room.desk.model()[Jobs].runs.get(&r1).unwrap().handoff[0].provisional);

    // Item 1 never connects: after 120s timeout, item 1's untouched provisional session is CLOSED,
    // while item 0's delivered session stays OPEN! Partial failure -> `NeedsYou`, baseline NOT advanced!
    room.passes(Duration::from_secs(125));
    drain_all_work(&mut room);
    let finished1 = room.desk.model()[Jobs].runs.get(&r1).unwrap();
    assert_eq!(finished1.phase.status(), Some(RunStatus::NeedsYou), "partial handoff failure must end as NeedsYou");
    assert!(room.desk.model()[Sessions].session(sess0).is_ok(), "delivered session must NEVER be closed");
    assert!(room.desk.model()[Sessions].session(sess1).is_err(), "untouched provisional session must be closed on 120s timeout");
    assert!(room.desk.model()[Jobs].jobs.get(&id("sweep")).unwrap().script_baselines.is_empty(), "failed delivery must NOT advance baseline");

    // Run 2: "pr-1" (case-folded duplicate of still-open "PR-1") -> `StillOpen`; "PR-3" user-focused/touched BEFORE timeout -> NEVER closed!
    let r2 = room.runs_now("sweep").unwrap().run.unwrap();
    let s2 = spawn_and_start(&mut room);
    let payload2 = serde_json::json!([
        { "key": "pr-1", "folder": "/w/repo-a" },
        { "key": "PR-3", "folder": "/w/repo-c", "title": "User touches me" }
    ])
    .to_string();
    send_stdout(&mut room, s2, payload2.as_bytes());
    exit_child(&mut room, s2, Some(0));
    start_all_holder_children(&mut room);
    let run2 = room.desk.model()[Jobs].runs.get(&r2).unwrap().clone();
    assert_eq!(run2.handoff[0].status, HandoffStatus::StillOpen, "folded duplicate key while open must be StillOpen");
    let sess3 = run2.handoff[1].session.expect("item 1 session");
    let tab3 = run2.handoff[1].tab.expect("item 1 tab");

    let different = deckhand_protocol::id::ConversationId::named("another-conversation").unwrap();
    assert!(!crate::sessions::has_open_session_or_conversation(room.desk.model(), Some(sess0), Some(&different)), "a new conversation in the same session frees the key");
    // Focusing keeps the session open; it cannot count as delivery.
    room.asks(TabFocus { tab: tab3 }).unwrap();
    room.passes(LOOK);
    assert_eq!(room.desk.model()[Jobs].runs.get(&r2).unwrap().handoff[1].status, HandoffStatus::Failed);

    drain_all_work(&mut room);
    assert!(room.desk.model()[Jobs].jobs.get(&id("sweep")).unwrap().script_baselines.is_empty());
    assert!(room.desk.model()[Sessions].session(sess3).is_ok(), "user-touched provisional session must NEVER be closed on stop/timeout");
}

#[test]
fn handoff_exclusive_clone_publication_and_separate_failure_budget() {
    let mut room = with_handoff_env();
    room.has("cloner", "---\nid: cloner\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n# cloner\n\n## Script\n```sh\nemit\n```\n\n## Handoff\nFix {key}\n");
    room.passes(LOOK);

    // 1. Missing destination folder with `clone_url` -> clones into private sibling, then publishes atomically;
    // if destination appears (even as an empty directory!) before publication, exclusive publish FAILS cleanly and cleans ONLY sibling!
    let r1 = room.runs_now("cloner").unwrap().run.unwrap();
    let s1 = spawn_and_start(&mut room);
    let payload = serde_json::json!([{ "key": "c1", "folder": "/w/cloned-target", "clone_url": "https://example.com/repo.git" }]).to_string();
    send_stdout(&mut room, s1, payload.as_bytes());
    // Stop after WriteItemFiles to get the exact private sibling chosen for this clone.
    room.desk.holder(|h| {
        let mut frames = vec![h.ends(s1, Some(0))];
        frames.extend(h.reads_all());
        frames
    });
    room.passes(Duration::ZERO);
    let sibling_path = room.desk.model()[Jobs].runs.get(&r1).unwrap().handoff[0].clone_tmp.as_ref().expect("clone_tmp must be staged as a private sibling").path().to_string_lossy().into_owned();
    assert_ne!(sibling_path, "/w/cloned-target");
    assert!(sibling_path.contains(".dh-clone-"), "sibling: {sibling_path}");
    let clone_q = format!("/w: git clone -- https://example.com/repo.git {sibling_path}");
    let disk_clone = files(&room.desk);
    let sib_for_closure = sibling_path.clone();
    room.desk.there.0.borrow().answers.to::<deckhand_files::program::Ran>(&clone_q, move || {
        // Git stages files into the private sibling directory, AND concurrently destination appears as an empty dir!
        disk_clone.folder(&sib_for_closure);
        disk_clone.put(format!("{sib_for_closure}/README.md"), b"cloned");
        disk_clone.folder("/w/cloned-target");
        Ok(deckhand_files::program::Ran { end: deckhand_files::program::End::Code(0), said: vec![], cut: false })
    });
    drain_all_work(&mut room);

    // Exclusive publication MUST FAIL cleanly (not overwrite empty dir!), clean up sibling, and end zero-progress transient failure as Failed!
    let ended = room.desk.model()[Jobs].runs.get(&r1).unwrap();
    assert_eq!(ended.phase.status(), Some(RunStatus::Failed), "zero-progress clone failure must end Failed");
    assert_eq!(ended.handoff[0].status, HandoffStatus::Failed);
    assert!(files(&room.desk).get(format!("{sibling_path}/README.md")).is_none(), "private sibling must be cleaned up");
    assert!(files(&room.desk).get("/w/cloned-target/README.md").is_none(), "destination must not be overwritten");
}

#[test]
fn commands_runs_report_mark_read_followup_open_and_retention() {
    let mut room = with_handoff_env();
    room.desk.watch(&mut room.window, &[ViewName::Notifications]);
    room.desk.says(&room.window, &ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }));
    room.passes(Duration::ZERO);
    room.has("rep", "---\nid: rep\nenabled: true\nschedule: manual\nfolder: /w/site\nscript_env: [GH_TOKEN]\n---\n# rep\n\n## Prompt\nReport.\n");
    room.has("quiet-note", "---\nid: quiet-note\nenabled: true\nschedule: manual\nfolder: /w/site\nnotify: never\n---\n# quiet-note\n\n## Prompt\nQuiet.\n");
    room.passes(LOOK);

    // 1. Complete a run with a secret in its answer and an opened session link.
    let r1 = room.runs_now("rep").unwrap().run.unwrap();
    let c1 = spawn_and_start(&mut room);
    let pi_out = serde_json::json!({
        "type": "message_end",
        "message": { "role": "assistant", "usage": { "cost": { "total": 0.42 }, "totalTokens": 321 }, "content": [{ "type": "text", "text": format!("All clear, token={SECRET}") }] }
    })
    .to_string()
        + "\n";
    send_stdout(&mut room, c1, pi_out.as_bytes());
    // Seed an opened link on r1 so we can verify `last_opened` preservation across r2!
    room.desk.does(|cx| {
        cx.model[Jobs].runs.change(&r1).unwrap().opened.push(state::OpenedRecord { folder: Some(place("/w/repo-a")), project: None, session: None, conversation: None });
    });
    exit_child(&mut room, c1, Some(0));

    // Unread after normal Ok run (`notify: always`).
    assert_eq!(room.row("rep").unread, Count::from(1));
    let runs_reply = room.asks(JobRuns { job: id("rep"), limit: Some(Positive::new(10).unwrap()) }).unwrap();
    assert_eq!(runs_reply.runs.len(), 1);
    assert!(!runs_reply.runs[0].read);
    assert_ne!(runs_reply.runs[0].handled, Some(true));
    assert_eq!(runs_reply.runs[0].cost_usd, Some(0.42));

    // 2. `JobReport` inline read does NOT mark read and redacts secret!
    let local_rep = room.asks(JobReport { job: id("rep"), run: Some(r1.clone()) }).unwrap();
    assert!(!local_rep.text.as_str().contains(SECRET));
    assert_eq!(room.row("rep").unread, Count::from(1), "inline JobReport must NOT mark read");

    // 3. `JobMarkRead` sets `read` and `handled` separately!
    let one_rep = OrAll::This(OneJob { job: id("rep") });
    room.asks(JobMarkRead { which: one_rep.clone(), run: Some(r1.clone()), handled: Some(false) }).unwrap();
    assert_eq!(room.row("rep").unread, Count::from(0));
    let after_read = room.asks(JobRuns { job: id("rep"), limit: None }).unwrap().runs.pop().unwrap();
    assert!(after_read.read && after_read.handled != Some(true), "dismissal `handled` must remain separate from `read`");
    room.asks(JobMarkRead { which: one_rep, run: Some(r1.clone()), handled: Some(true) }).unwrap();
    assert_eq!(room.asks(JobRuns { job: id("rep"), limit: None }).unwrap().runs[0].handled, Some(true));

    // 4. `JobOpen(Report)` marks unread run read on success; `JobOpen(Note)` opens note; `JobOpen(RunFolder)` reveals!
    let _r2 = room.runs_now("rep").unwrap().run.unwrap();
    let c2 = spawn_and_start(&mut room);
    exit_child(&mut room, c2, Some(0));
    assert_eq!(room.row("rep").unread, Count::from(1));
    // r2 opened nothing new -> `JobRow.last.opened` keeps r1's `last_opened` links!
    assert!(!room.row("rep").last.unwrap().opened.unwrap_or_default().is_empty(), "must preserve previous last_opened when nothing new opens");

    let opened_rep = room.asks(JobOpen { job: id("rep"), what: JobPart::Report }).unwrap();
    assert!(opened_rep.tab.is_some());
    assert_eq!(room.row("rep").unread, Count::from(0), "successful JobOpen(Report) must mark read");

    let opened_note = room.asks(JobOpen { job: id("rep"), what: JobPart::Note }).unwrap();
    assert!(opened_note.tab.is_some());

    let _ = room.desk.hears(&mut room.window);
    let mut win = room.window.clone();
    room.desk.asks(&mut win, JobOpen { job: id("rep"), what: JobPart::RunFolder });
    room.passes(Duration::ZERO);
    let heard = room.desk.hears(&mut win);
    let call_id = heard
        .iter()
        .find_map(|m| match m {
            CoreMessage::Call(call) if matches!(call.what, CallWhat::Reveal(_)) => Some(call.call),
            _ => None,
        })
        .expect("JobOpen(RunFolder) must send CallWhat::Reveal");
    let ok = Final::Ok(WithReply { reply: deckhand_protocol::json::Typed::of(&Done {}) });
    room.desk.says(&win, &ClientMessage::Answer(Answer { call: call_id, answer: ok }));
    room.passes(Duration::ZERO);
    room.window = win;

    // 5. `JobFollowUp` marks read BEFORE sending EVEN WHEN Atlas delivery fails (no Atlas session)!
    let r3 = room.runs_now("rep").unwrap().run.unwrap();
    let c3 = spawn_and_start(&mut room);
    exit_child(&mut room, c3, Some(0));
    assert_eq!(room.row("rep").unread, Count::from(1));
    let err = room.asks(JobFollowUp { job: id("rep"), run: Some(r3.clone()) }).unwrap_err();
    assert_eq!(err.code(), ErrorCode::NotNow);
    assert!(room.desk.model()[Jobs].runs.get(&r3).unwrap().read, "JobFollowUp MUST mark read BEFORE sending even if sending fails!");
    assert_eq!(room.row("rep").unread, Count::from(0));

    // 6. `notify: never` run starts as `read = true` (not unread) and does NOT ring bell, while `job.finished` still emits!
    let _ = room.desk.hears(&mut room.window);
    let rq = room.runs_now("quiet-note").unwrap().run.unwrap();
    let cq = spawn_and_start(&mut room);
    let _ = room.desk.hears(&mut room.window);
    exit_child(&mut room, cq, Some(0));
    assert!(
        room.desk.hears(&mut room.window).iter().any(|m| matches!(m, CoreMessage::Event(ev) if matches!(ev.what, Happened::JobFinished(_)))),
        "job.finished must always emit even for notify: never"
    );
    assert!(room.desk.model()[Jobs].runs.get(&rq).unwrap().read, "notify: never must not start unread");
    assert_eq!(room.row("quiet-note").unread, Count::from(0));

    let see = See { model: room.desk.model(), who: &Caller::UserHere {}, client: None };
    assert!(!crate::activity::bell(&see).any(|notice| notice.job == Some(id("quiet-note"))));
    // 7. Retention: 100 runs / 30 days prunes old runs & their folders WITHOUT erasing current-month `spending`!
    let mut old_run_ids: Vec<RunId> = Vec::new();
    let base_ms = room.now().ms();
    room.desk.does(|cx| {
        for i in 0..105u32 {
            let rid = RunId::named(&format!("run_20260302T090000Z-{i:016x}")).unwrap();
            let mut run = state::Run::new(&id("rep"), state::seen(cx.model, &id("rep")).unwrap().1);
            run.phase = Phase::Ended(state::End { at: Wall::at(base_ms - i64::from(105 - i) * 1000), since: Wall::at(base_ms - i64::from(105 - i) * 1000 - 500), status: RunStatus::Ok, why: None });
            run.owes.clear();
            run.read = true;
            run.notified = true;
            cx.model[Jobs].runs.insert(rid.clone(), run);
            cx.model[Jobs].spending.insert(rid.clone(), state::Spent { at: Wall::at(base_ms), usd: Some(0.10) });
            old_run_ids.push(rid);
        }
    });
    // Put a session file inside the oldest run's directory to verify retention cleans its artifacts on disk!
    let oldest_dir = state::run_dir(room.desk.model(), &id("rep"), &old_run_ids[0]);
    let oldest_sess = oldest_dir.inside("steps").unwrap().inside("step-1.session.jsonl").unwrap();
    files(&room.desk).put(oldest_sess.path().to_str().unwrap(), b"{}\n");

    let owned = files(&room.desk).about(oldest_dir.path()).unwrap().id;
    room.desk.does(|cx| cx.model[Jobs].runs.change(&old_run_ids[0]).unwrap().directory = Some(owned));
    // An old failed report is still outstanding when retention runs.
    let r_trig = room.runs_now("rep").unwrap().run.unwrap();
    let c_trig = spawn_and_start(&mut room);
    room.desk.does(|cx| {
        charge(cx, &r_trig, Some(0.05));
        cx.model[Jobs].runs.change(&old_run_ids[1]).unwrap().owes.insert(state::Owed::Report);
        super::super::report::prune_retention(cx, &id("rep"));
    });
    exit_child(&mut room, c_trig, Some(0));

    let kept_runs = room.asks(JobRuns { job: id("rep"), limit: Some(Positive::new(200).unwrap()) }).unwrap().runs;
    assert_eq!(kept_runs.len(), 100, "retention must keep newest 100 runs");
    assert!(room.desk.model()[Jobs].runs.get(&old_run_ids[1]).is_none(), "a failed write cannot pin an expired run");
    assert!(room.desk.model()[Jobs].runs.get(&old_run_ids[0]).is_none(), "oldest run must be pruned");
    assert!(files(&room.desk).get(oldest_sess.path().to_str().unwrap()).is_none(), "pruned run's session file must be removed");
    // Spending for pruned run MUST STILL BE PRESERVED for current-month budget!
    assert_eq!(room.desk.model()[Jobs].spending.get(&old_run_ids[0]).and_then(|s| s.usd), Some(0.10), "100-run retention must NEVER erase current-month spending");
}

#[test]
fn browser_receives_a_finished_project_and_multiline_report() {
    let mut room = with_handoff_env();
    let [project] = projects(&mut room.desk, ["/w/repo-a"]);
    room.window = room.desk.window();
    let mut browser = room.desk.browser();
    room.desk.says(&browser, &ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }));
    room.job("remote", "manual", "");
    room.passes(LOOK);
    let run = room.runs_now("remote").unwrap().run.unwrap();
    let child = spawn_and_start(&mut room);
    room.desk.does(|cx| cx.model[Jobs].runs.change(&run).unwrap().opened.push(state::OpenedRecord { folder: Some(place("/w/repo-a")), project: Some(project), session: None, conversation: None }));
    let output = format!("/w/repo-a\n{}\nend", "long content ".repeat(100));
    let line = serde_json::json!({"type":"message_end","message":{"role":"assistant","content":output}}).to_string() + "\n";
    send_stdout(&mut room, child, line.as_bytes());
    exit_child(&mut room, child, Some(0));
    assert!(room.desk.hears(&mut browser).iter().any(|m| matches!(m,CoreMessage::Event(e) if matches!(&e.what,Happened::JobFinished(f) if f.run.opened.as_ref().unwrap()[0].folder.is_none() && f.run.opened.as_ref().unwrap()[0].project==Some(project)))));
    let report = room.asked(&mut browser, JobReport { job: id("remote"), run: Some(run) }).unwrap();
    assert!(!report.truncated && report.text.as_str().contains("\nend") && !report.text.as_str().contains("/w/repo-a"));
}

#[test]
fn unreadable_report_stays_unread_and_recent_note_is_retried() {
    let mut room = with_handoff_env();
    room.job("recent", "manual", "notify: attention\n");
    room.passes(LOOK);
    let rid = room.runs_now("recent").unwrap().run.unwrap();
    let child = spawn_and_start(&mut room);
    files(&room.desk).mode(super::desk::NOTES, 0o500);
    exit_child(&mut room, child, Some(0));
    assert!(!room.says("recent").unwrap().contains("## Recent runs"));
    files(&room.desk).mode(super::desk::NOTES, 0o700);
    room.passes(Duration::from_secs(35));
    assert!(room.says("recent").unwrap().contains("## Recent runs"));
    let see = See { model: room.desk.model(), who: &Caller::UserHere {}, client: None };
    assert_eq!(crate::activity::bell(&see).filter(|n| n.job == Some(id("recent"))).count(), 1);
    files(&room.desk).delete(state::report_path(room.desk.model(), &id("recent"), &rid).path());
    assert!(room.asks(JobOpen { job: id("recent"), what: JobPart::Report }).is_err());
    assert!(!room.desk.model()[Jobs].runs.get(&rid).unwrap().read);
}

#[test]
fn documented_items_are_validated_and_rendered_as_files() {
    let mut room = with_handoff_env();
    room.has("items","---\nid: items\nenabled: true\nschedule: manual\nfolder: /w/site\nscript_env: [GH_TOKEN]\n---\n## Script: found\n```sh\nscan\n```\n## Handoff\n{key} {prev} {script_output} {found} {item_file}\n");
    room.passes(LOOK);
    let rid = room.runs_now("items").unwrap().run.unwrap();
    let child = spawn_and_start(&mut room);
    files(&room.desk).put("/w/data", format!("body {SECRET}"));
    files(&room.desk).folder("/home/ada/chats");
    let payload = serde_json::json!({"items":[
        {"key":"missing"}, {"key":".bad","folder":"/w/repo-b"},
        {"key":"bad","folder":"/w/repo-c","clone_url":"file:///other"},
        {"key":"chats","folder":"/home/ada/chats"},
        {"key":"valid","folder":"/w/repo-a","file":"/w/data"}
    ]})
    .to_string();
    send_stdout(&mut room, child, payload.as_bytes());
    exit_child(&mut room, child, Some(0));
    let run = room.desk.model()[Jobs].runs.get(&rid).unwrap();
    assert_eq!(run.handoff.len(), 5);
    assert!(run.handoff[..4].iter().all(|it| it.status == HandoffStatus::Failed && it.session.is_none()));
    assert!(run.handoff[3].reason.as_ref().unwrap().as_str().contains("Chats"));
    let valid = &run.handoff[4];
    assert!(valid.session.is_some());
    let prompt = valid.prompt_text.as_ref().unwrap();
    assert!(prompt.contains("handoff/valid.md") && !prompt.contains("body") && !prompt.contains('{'));
    assert_eq!(prompt.matches("found.out").count(), 3);
    let body = String::from_utf8(files(&room.desk).get(valid.item_file.as_ref().unwrap().path()).unwrap()).unwrap();
    assert!(body.contains("body") && !body.contains(SECRET));
}

#[test]
fn clone_failure_leaves_session_budget_and_stop_cancels_git() {
    for cause in ["git", "collision", "stop", "restart", "cancelled", "before_publish"] {
        let mut room = with_handoff_env();
        room.has("budget", "---\nid: budget\nenabled: true\nschedule: manual\nfolder: /w/site\nmax_sessions: 1\n---\n## Script\n```sh\nscan\n```\n## Handoff\nFix {key}\n");
        room.passes(LOOK);
        let rid = room.runs_now("budget").unwrap().run.unwrap();
        let child = spawn_and_start(&mut room);
        send_stdout(&mut room, child, br#"[{"key":"bad","folder":"/w/missing","clone_url":"https://example.com/a"},{"key":"good","folder":"/w/repo-a"},{"key":"extra","folder":"/w/repo-b"}]"#);
        room.desk.holder(|h| vec![h.ends(child, Some(0))]);
        room.passes(Duration::ZERO);
        let tmp = room.desk.model()[Jobs].runs.get(&rid).unwrap().handoff[0].clone_tmp.clone().unwrap();
        if matches!(cause, "stop" | "restart") {
            room.desk.works("PrepareClone");
            room.passes(LOOK);
            assert!(room.desk.is_at_work("CloneRepo"));
            assert!(files(&room.desk).about(tmp.path()).is_some());
            room.asks(JobStop { which: OrAll::This(OneJob { job: id("budget") }) }).unwrap();
            assert!(!room.desk.there.0.borrow().cancelled.is_empty());
            assert!(room.desk.model()[Jobs].runs.get(&rid).unwrap().handoff[0].clone_tmp.is_none());
            if cause == "restart" {
                room.desk.restart(crate::engine::testing::Ends::Killed); // Git never replies.
                room.knows();
                room.passes(LOOK);
            }
            drain_all_work(&mut room);
            assert!(files(&room.desk).about(tmp.path()).is_none());
        } else {
            if cause == "collision" {
                files(&room.desk).put(tmp.path().join("unrelated"), b"mine");
            } else {
                let disk = files(&room.desk);
                let sibling = tmp.clone();
                room.desk.there.0.borrow().answers.to::<deckhand_files::program::Ran>(&format!("/w: git clone -- https://example.com/a {}", tmp.path().display()), move || {
                    assert!(disk.about(sibling.path()).is_some());
                    disk.put(sibling.path().join("README"), b"partial checkout");
                    if matches!(cause, "cancelled" | "before_publish") {
                        disk.steps().is_cancelled(true); // Git and the worker's Files share this gate.
                    }
                    let code = if cause == "before_publish" { 0 } else { 1 };
                    Ok(deckhand_files::program::Ran { end: deckhand_files::program::End::Code(code), said: vec![], cut: false })
                });
            }
            drain_all_work(&mut room);
            let run = room.desk.model()[Jobs].runs.get(&rid).unwrap();
            assert!(room.desk.there.0.borrow().answers.all_given());
            assert!(files(&room.desk).about("/w/missing").is_none());
            assert_eq!(files(&room.desk).about(tmp.path()).is_some(), cause == "collision", "{cause}");
            assert_eq!(files(&room.desk).get(tmp.path().join("unrelated")).is_some(), cause == "collision");
            assert_eq!(run.clone_failures, 1);
            assert!(run.handoff[1].session.is_some());
            assert_eq!(run.handoff[2].status, HandoffStatus::OverLimit);
        }
    }
}

#[test]
fn retention_never_removes_replacements_and_retries_owned_directories() {
    let mut room = with_handoff_env();
    room.job("expire", "manual", "");
    room.passes(LOOK);
    let mut dirs = vec![];
    for _ in 0..3 {
        let rid = room.runs_now("expire").unwrap().run.unwrap();
        let child = spawn_and_start(&mut room);
        exit_child(&mut room, child, Some(0));
        let dir = state::run_dir(room.desk.model(), &id("expire"), &rid);
        dirs.push(dir.path().to_owned());
    }
    let disk = files(&room.desk);
    disk.put(dirs[2].join("steps/session.session.jsonl"), b"conversation");
    disk.put("/w/unrelated/mine", b"untouched");
    disk.delete(&dirs[0]);
    disk.link(&dirs[0], "/w/unrelated");
    disk.delete(&dirs[1]);
    disk.put(dirs[1].join("mine"), b"untouched");
    disk.mode(&dirs[2], 0o000);
    room.desk.there.0.borrow_mut().wall += 31 * 86400000;
    room.desk.does(|cx| super::super::report::prune_retention(cx, &id("expire")));
    room.passes(Duration::ZERO);
    assert!(disk.get("/w/unrelated/mine").is_some());
    assert!(disk.get(dirs[1].join("mine")).is_some());
    assert!(disk.about(&dirs[2]).is_some());
    disk.mode(&dirs[2], 0o700);
    room.passes(Duration::from_secs(35));
    assert!(disk.about(&dirs[2]).is_none());
    assert!(disk.get(dirs[2].join("steps/session.session.jsonl")).is_none());
}

#[test]
fn pause_during_item_writes_prevents_session_open() {
    let mut room = with_handoff_env();
    room.has("hold", "---\nid: hold\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n## Script\n```sh\nscan\n```\n## Handoff\nFix {key}\n");
    room.passes(LOOK);
    let run = room.runs_now("hold").unwrap().run.unwrap();
    let child = spawn_and_start(&mut room);
    send_stdout(&mut room, child, br#"[{"key":"a","folder":"/w/repo-a"}]"#);
    room.desk.holder(|h| vec![h.ends(child, Some(0))]);
    room.desk.works("WriteStepOutput");
    room.desk.later(Duration::ZERO);
    room.desk.works("ReadStepOutput");
    assert!(room.desk.is_at_work("WriteItemFiles"));
    room.asks(JobPause { which: OrAll::This(OneJob { job: id("hold") }) }).unwrap();
    drain_all_work(&mut room);
    let ended = room.desk.model()[Jobs].runs.get(&run).unwrap();
    assert!(ended.opened.is_empty());
    assert_eq!(ended.phase.status(), Some(RunStatus::StoppedByPause));
    assert!(ended.read);
    let see = See { model: room.desk.model(), who: &Caller::UserHere {}, client: None };
    assert!(crate::activity::bell(&see).any(|notice| notice.job == Some(id("hold"))));
    assert!(room.desk.model()[Jobs].jobs.get(&id("hold")).unwrap().handoff_open.is_empty());
}

#[test]
fn quiet_and_unchanged_ring_without_unread_and_long_reports_say_they_are_cut() {
    let mut room = with_handoff_env();
    room.has("count", "---\nid: count\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n## Script\n```sh\nscan\n```\n");
    room.passes(LOOK);
    let mut browser = room.desk.browser();
    let large = "output line\n".repeat(22000);
    for (out, status) in [("", RunStatus::Quiet), (&*large, RunStatus::Ok), (&*large, RunStatus::Unchanged)] {
        let rid = room.runs_now("count").unwrap().run.unwrap();
        let child = spawn_and_start(&mut room);
        send_stdout(&mut room, child, out.as_bytes());
        exit_child(&mut room, child, Some(0));
        let run = room.desk.model()[Jobs].runs.get(&rid).unwrap();
        assert_eq!(run.phase.status(), Some(status));
        assert_eq!(run.read, status != RunStatus::Ok);
        assert!(run.report_text.as_ref().unwrap().len() <= super::super::report::REPORT_INLINE_BYTES_MAX);
        let see = See { model: room.desk.model(), who: &Caller::UserHere {}, client: None };
        let Phase::Ended(end) = &run.phase else { panic!("expected ended run") };
        assert!(crate::activity::bell(&see).any(|notice| notice.job == Some(id("count")) && notice.at == end.at));
        if status == RunStatus::Ok {
            let report = room.asked(&mut browser, JobReport { job: id("count"), run: Some(rid) }).unwrap();
            assert!(report.truncated && report.text.as_str().len() > 250_000);
        }
        room.passes(LOOK);
    }
}

#[test]
fn clone_program_is_noninteractive_and_only_uses_approved_transports() {
    let mut room = with_handoff_env();
    room.desk.does(|cx| {
        let run = super::super::handoff::build_clone_run(cx, &place("/w"), "git@example.com:repo", &place("/w/.dh-clone-example")).unwrap();
        run.by(|program| {
            for (name, value) in [
                ("GIT_TERMINAL_PROMPT", "0"),
                ("GIT_ASKPASS", "/usr/bin/false"),
                ("SSH_ASKPASS", "/usr/bin/false"),
                ("SSH_ASKPASS_REQUIRE", "force"),
                ("GIT_ALLOW_PROTOCOL", "https:ssh"),
                ("GIT_CONFIG_COUNT", "0"),
                ("GIT_CONFIG_PARAMETERS", ""),
            ] {
                assert_eq!(program.env.get(name).map(String::as_str), Some(value), "{name}");
            }
            assert_eq!(program.args, ["clone", "--", "git@example.com:repo", "/w/.dh-clone-example"]);
            assert_eq!(program.within, Duration::from_secs(600));
            Ok(())
        })
        .unwrap();
    });
}
