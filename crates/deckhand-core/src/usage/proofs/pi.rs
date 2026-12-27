//! What Pi used, from its chats as they change, on a made-up disk and on a real one.

use std::{fs, path::Path, sync::Arc};

use proptest::prelude::*;

use super::*;
use crate::{
    engine::{
        io::{Outside, Work},
        testing::{
            a_real_worker, a_worker,
            disk::{Disk, Steps},
        },
    },
    usage::{
        pi::{Came, Chats, Scan},
        sums::Sums,
    },
};

const SESSIONS: &str = "/home/ada/.pi/agent/sessions";
const DAY: i64 = 24 * 60 * 60 * 1000;

fn moment(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).unwrap().to_string()
}
fn said(at: i64, provider: &str, tokens: u64) -> Value {
    let usage = json!({ "input": tokens, "output": 0, "cacheRead": 0, "cacheWrite": 0, "cost": { "total": 0.25 } });
    json!({ "type": "message", "timestamp": moment(at), "message": { "role": "assistant", "provider": provider, "model": "m", "usage": usage } })
}
fn text(lines: &[Value]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}
/// All steps of one look.
fn looks(outside: &mut dyn Outside, folder: &str, before: &Arc<Chats>, now: i64) -> Result<(Arc<Chats>, Sums), ErrorCode> {
    let mut scan = Scan::of(vec![at(folder)], before.clone(), Wall::at(now));
    for _ in 0..10_000 {
        scan = match scan.work(outside).map_err(|why| why.code())? {
            Came::Goes(scan) => scan,
            Came::Through { chats, sums } => return Ok((Arc::new(chats), sums)),
        };
    }
    panic!("it never ends");
}
fn sums_of(disk: &Disk) -> Sums {
    looks(&mut a_worker(disk.files()), SESSIONS, &Arc::default(), NOON).unwrap().1
}
/// `openai 10`, by what was used in the month.
fn used(sums: &Sums) -> Vec<String> {
    let mut all: Vec<_> = sums.providers.iter().map(|it| format!("{} {}", it.name, it.used[2].tokens)).collect();
    all.sort();
    all
}
fn roles(sums: &Sums) -> Vec<String> {
    let mut all: Vec<_> = sums.roles.iter().map(|it| format!("{} {}x{}", it.role.as_ref().map_or("-", |name| name.as_str()), it.month.runs, it.month.tokens)).collect();
    all.sort();
    all
}

// ---- what is in a chat

#[test]
fn everything_that_a_model_used_counts_once() {
    let disk = Disk::default();
    let usage = |usage: Value| json!({ "type": "message", "timestamp": moment(NOON - 60_000), "message": { "role": "assistant", "provider": " Antigravity ", "model": "default", "usage": usage } });
    let summary = |kind: &str, usage: Value| json!({ "type": kind, "id": "x", "timestamp": moment(NOON - 60_000), "summary": "S", "usage": usage });
    let lines = [
        json!({ "type": "model_change", "provider": "antigravity", "modelId": "default" }),
        // Before any answer: the model that was chosen wrote it.
        summary("branch_summary", json!({ "input": 10, "output": 1, "agyActual": { "input": 20 }, "cost": { "total": 0 } })),
        // Field by field, a real 0 among them.
        usage(json!({ "input": 7678, "output": 4000, "cacheRead": 176_322, "cacheWrite": 5, "agyActual": { "input": 655_853, "output": "lots", "cacheRead": 14_862_409, "cacheWrite": 0 } })),
        usage(json!({ "input": 0, "output": 0, "cacheRead": 350_000, "cacheWrite": 0, "agyActual": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 } })),
        usage(json!({ "input": 1200, "output": 80, "cacheRead": 300, "cacheWrite": 7 })),
        summary("compaction", json!({ "input": 9000, "output": 700 })),
        json!({ "type": "model_change", "provider": "anthropic", "modelId": "claude-sonnet" }),
        summary("compaction", json!({ "input": 3000, "output": 200, "cost": { "total": 0.02 } })),
        json!({ "type": "compaction", "id": "c3", "timestamp": moment(NOON), "summary": "S" }),
        // What a program printed is nobody's answer.
        json!({ "type": "message", "message": { "role": "toolResult", "content": [{ "type": "text", "text": "\"usage\"" }] } }),
    ];
    disk.put(format!("{SESSIONS}/site/2026_a.jsonl"), text(&lines));
    let sums = sums_of(&disk);
    let antigravity = 21 + (655_853 + 4000 + 14_862_409) + (1200 + 80 + 300 + 7) + 9700;
    assert_eq!(used(&sums), ["anthropic 3200".to_string(), format!("antigravity {antigravity}")]);
    assert_eq!(sums.providers.iter().map(|it| it.used[0].turns.get()).collect::<Vec<_>>(), [4, 1], "a call that used nothing is none");
    assert_eq!(sums.providers[1].models[0].model.as_str(), "claude-sonnet");
}

/// Whose role it is says its header, an extension, or what it was told, in this order as they come, and then its folder. Never what a
/// program printed or it says itself.
#[test]
fn a_helper_is_named_by_whoever_may_say_it() {
    let tag = |name: &str| format!("<active_agent name=\"{name}\"/>");
    let message = |role: &str, text: &str| json!({ "type": "message", "message": { "role": role, "content": [{ "type": "text", "text": text }] } });
    let header = |more: Value| {
        let mut it = json!({ "type": "session", "id": "x", "timestamp": moment(NOON - 9000) });
        it.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        it
    };
    let run = |place: &str, before: &[Value], expected: &str| {
        let disk = Disk::default();
        disk.put(format!("{SESSIONS}/site/2026_a/{place}/session.jsonl"), text(&[before, &[said(NOON - 1000, "openai", 5)]].concat()));
        assert_eq!(roles(&sums_of(&disk)), [format!("{expected} 1x5")], "{place} {before:?}");
    };
    run("x/run-0", &[header(json!({ "agentRole": "deckhand.reviewer" }))], "deckhand.reviewer");
    run("x/run-0", &[message("user", &tag("deckhand.worker"))], "deckhand.worker");
    run("x/run-0", &[message("toolResult", &tag("deckhand.evil")), message("assistant", &tag("deckhand.evil"))], "subagent");
    run("deckhand.worker/run-0", &[message("toolResult", &tag("deckhand.evil"))], "deckhand.worker");
    run("deckhand.worker/run-0", &[message("user", &tag("deckhand.reviewer"))], "deckhand.reviewer");
    run("x/run-0", &[], "subagent");
}

/// How long a helper ran: from its first line to its last. That its chat was made long before says nothing.
#[test]
fn a_helpers_time_is_that_of_its_lines() {
    let disk = Disk::default();
    let lines = [json!({ "type": "session", "id": "x", "timestamp": moment(NOON - DAY) }), said(NOON - 9000, "openai", 5), said(NOON - 2000, "openai", 5)];
    disk.put(format!("{SESSIONS}/site/2026_a/x/run-0/session.jsonl"), text(&lines));
    assert_eq!(sums_of(&disk).roles[0].average_ms.map(|it| it.get()), Some(7000));
}

// ---- which files

#[test]
fn links_and_what_is_hidden_and_artifacts_are_passed_over() {
    let disk = Disk::default();
    let chat = |tokens| text(&[said(NOON, "openai", tokens)]);
    disk.put(format!("{SESSIONS}/site/2026_a.jsonl"), chat(1));
    disk.put(format!("{SESSIONS}/site/2026_a/b/c/session.jsonl"), chat(10));
    for (path, tokens) in [
        (".hidden/2026_a.jsonl", 100),
        ("site/.2026_a.jsonl", 200),
        ("site/2026_a.txt", 400),
        ("2026_a.jsonl", 800),
        ("site/subagent-artifacts/x.jsonl", 1600),
        ("site/2026_a/b/c/d/session.jsonl", 3200),
    ] {
        disk.put(format!("{SESSIONS}/{path}"), chat(tokens));
    }
    disk.put("/home/ada/elsewhere/2026_x.jsonl", chat(6400));
    disk.link(format!("{SESSIONS}/linked"), "/home/ada/elsewhere");
    disk.link(format!("{SESSIONS}/site/linked.jsonl"), "/home/ada/elsewhere/2026_x.jsonl");
    disk.pipe(format!("{SESSIONS}/site/pipe.jsonl"));
    disk.put(format!("{SESSIONS}/site/large.jsonl"), format!("{}{}", chat(12_800), " ".repeat(64 << 10)));
    assert_eq!(used(&sums_of(&disk)), ["openai 11"]);
    // But the folder of all of them can be a link itself.
    let linked = Disk::default();
    linked.put("/mnt/chats/site/2026_a.jsonl", chat(3));
    linked.link(SESSIONS, "/mnt/chats");
    assert_eq!(used(&sums_of(&linked)), ["openai 3"]);
    assert_eq!(used(&sums_of(&Disk::default())), [""; 0]);
}

/// (Tests have bounds of 60 and 40.) Of helpers the newest folders are seen, and neither kind keeps the other out.
#[test]
fn too_many_helpers_never_hide_the_users_own_chats() {
    let disk = Disk::default();
    disk.put(format!("{SESSIONS}/site/2026_a.jsonl"), text(&[said(NOON, "own", 1)]));
    for n in 0..45 {
        disk.put(format!("{SESSIONS}/site/2026_{n:02}/run-0/session.jsonl"), text(&[said(NOON, "helper", 1)]));
    }
    disk.put(format!("{SESSIONS}/site/2026_new/run-0/session.jsonl"), text(&[said(NOON, "newest", 1)]));
    let sums = sums_of(&disk);
    let names = used(&sums);
    assert!(names.contains(&"own 1".into()) && names.contains(&"newest 1".into()), "{names:?}");
    assert_eq!(names.len(), 3);
    let helpers = sums.providers.iter().find(|it| it.name.as_str() == "helper").unwrap().used[2].turns.get();
    assert!((10..30).contains(&helpers), "{helpers} of 45, with 40 things to look at");
    // The other way round.
    let disk = Disk::default();
    disk.put(format!("{SESSIONS}/a/2026_x/run-0/session.jsonl"), text(&[said(NOON, "helper", 1)]));
    (0..90).for_each(|n| disk.put(format!("{SESSIONS}/a/2026_y{n:02}.jsonl"), text(&[said(NOON, "own", 1)])));
    let sums = sums_of(&disk);
    let own = sums.providers.iter().find(|it| it.name.as_str() == "own").unwrap().used[2].turns.get();
    assert!((50..=60).contains(&own), "{own} of 90, with 60 things to look at");
    assert!(used(&sums).contains(&"helper 1".into()));
}

// ---- as they change

/// Somebody does this to one of the files between two looks, or in the middle of one.
#[derive(Debug, Clone)]
enum Does {
    Adds(usize, u64),
    /// Half a line, which the next one ends.
    AddsHalf(usize, u64),
    Replaces(usize, u64),
    /// In its place, with the same thing on the disk.
    Rewrites(usize, u64),
    Deletes(usize),
}
const FILES: [&str; 3] = ["site/2026_a.jsonl", "site/2026_a/deckhand.worker/run-0/session.jsonl", "home/2026_b.jsonl"];
impl Does {
    fn does(&self, disk: &Disk) {
        let path = |n: &usize| format!("{SESSIONS}/{}", FILES[*n]);
        let line = |tokens: &u64| text(&[said(NOON - *tokens as i64 * 1000, ["openai", "anthropic"][*tokens as usize % 2], *tokens)]);
        let and = |n: &usize, more: &str| [&disk.get(path(n)).unwrap_or_default(), more.as_bytes()].concat();
        match self {
            Self::Adds(n, tokens) => disk.put(path(n), and(n, &line(tokens))),
            Self::AddsHalf(n, tokens) => disk.put(path(n), and(n, line(tokens).split_at(40).0)),
            Self::Replaces(n, tokens) => disk.put_anew(path(n), line(tokens)),
            Self::Rewrites(n, tokens) => disk.put(path(n), line(tokens).repeat(3)),
            Self::Deletes(n) if disk.get(path(n)).is_some() => disk.delete(path(n)),
            Self::Deletes(_) => {}
        }
    }
}
fn a_change() -> impl Strategy<Value = Does> {
    let of = || (0..FILES.len(), 1..50_u64);
    prop_oneof![
        3 => of().prop_map(|(n, tokens)| Does::Adds(n, tokens)),
        1 => of().prop_map(|(n, tokens)| Does::AddsHalf(n, tokens)),
        1 => of().prop_map(|(n, tokens)| Does::Replaces(n, tokens)),
        1 => of().prop_map(|(n, tokens)| Does::Rewrites(n, tokens)),
        1 => (0..FILES.len()).prop_map(Does::Deletes),
    ]
}
proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    /// Whatever happened to the files, a look with all that was known before finds what one does that knows nothing.
    #[test]
    fn what_is_known_changes_nothing_in_the_sums(rounds in prop::collection::vec((prop::collection::vec(a_change(), 0..4), 0..12_usize, prop::option::of(a_change())), 1..8)) {
        let disk = Disk::default();
        disk.folder(SESSIONS);
        let mut known = Arc::default();
        for (changes, after, meanwhile) in rounds {
            changes.iter().for_each(|change| change.does(&disk));
            if let Some(change) = meanwhile {
                disk.meanwhile(after, move |disk| change.does(disk));
            }
            // (one in the middle can be in this look or in the next one)
            if let Ok((chats, _)) = looks(&mut a_worker(disk.files()), SESSIONS, &known, NOON) {
                known = chats;
            }
            disk.meanwhile(0, |_| {});
            let (chats, sums) = looks(&mut a_worker(disk.files()), SESSIONS, &known, NOON).unwrap();
            known = chats;
            prop_assert_eq!(sums, sums_of(&disk));
        }
    }
}

/// Nothing was written since, and it is another day: what was today's isn't any more, though nobody reads the chat again.
#[test]
fn a_chat_that_nobody_wrote_to_is_summed_up_anew() {
    let disk = Disk::default();
    let noon = 10 * DAY + DAY / 2;
    disk.put(format!("{SESSIONS}/site/2026_a.jsonl"), text(&[said(noon, "openai", 5)]));
    let mut known = Arc::default();
    for (now, turns) in [(noon, [1, 1, 1]), (11 * DAY - 1, [1, 1, 1]), (11 * DAY, [0, 1, 1]), (noon + 7 * DAY, [0, 1, 1]), (noon + 7 * DAY + 1, [0, 0, 1])] {
        let before: Vec<_> = Chats::clone(&known).into_values().collect();
        let (chats, sums) = looks(&mut a_worker(disk.files()), SESSIONS, &known, now).unwrap();
        assert_eq!(sums.providers[0].used.each_ref().map(|it| it.turns.get()), turns, "{now}");
        assert!(before.iter().all(|chat| chats.values().any(|it| Arc::ptr_eq(it, chat))), "it was read again");
        known = chats;
    }
}

/// The same with this machine's files, where a chat that nobody wrote to for a month isn't even read.
#[test]
fn a_real_folder_gives_the_same() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let now = 1_795_000_000_000;
    let file = |way: &str, written: i64, text: &str| {
        let path = root.join("sessions").join(way);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        written_at(&path, written);
    };
    file("site/2026_a.jsonl", now - 1000, &text(&[said(now - 2000, "openai", 5), said(now - 40 * DAY, "openai", 7)]));
    file("site/2026_a/deckhand.worker/run-0/session.jsonl", now, &text(&[said(now - 2000, "openai", 11)]));
    file("site/2026_old.jsonl", now - 31 * DAY, &text(&[said(now - 2000, "openai", 100)]));
    let folder = root.join("sessions");
    let look = |known: &Arc<Chats>| looks(&mut a_real_worker(&root, &Steps::default()), folder.to_str().unwrap(), known, now).unwrap();
    let (known, sums) = look(&Arc::default());
    assert_eq!(used(&sums), ["openai 16"]);
    assert_eq!(roles(&sums), ["- 1x5", "deckhand.worker 1x11"]);
    file("site/2026_a.jsonl", now, &text(&[said(now - 2000, "openai", 5), said(now - 40 * DAY, "openai", 7), said(now, "openai", 1000)]));
    assert_eq!(used(&look(&known).1), ["openai 1016"]);
}
fn written_at(path: &Path, ms: i64) {
    let at = std::time::UNIX_EPOCH + Duration::from_millis(ms as u64);
    fs::File::options().write(true).open(path).unwrap().set_modified(at).unwrap();
}

// ---- when, and who sees it

impl World {
    /// All steps of the look that is under way.
    fn scans(&mut self) {
        assert!(self.desk.is_at_work("PiUsage"), "nobody looks");
        while self.desk.is_at_work("PiUsage") {
            self.desk.works("PiUsage");
        }
    }
    fn chats(&self) -> Disk {
        self.desk.there.0.borrow().files.clone()
    }
    fn pi(&mut self) -> Vec<String> {
        self.view().rows.iter().map(|row| format!("{} {}", row.provider.as_ref().unwrap(), row.today.as_ref().unwrap().tokens)).collect()
    }
}

#[test]
fn pi_is_looked_at_once_unseen_and_then_while_it_is_shown() {
    let mut world = World::new(&["pi"]);
    world.chats().put(format!("{SESSIONS}/site/2026_a.jsonl"), text(&[said(NOON, "openai", 5)]));
    world.shows(true, true);
    world.later(10 * MINUTE);
    assert!(!world.desk.is_at_work("PiUsage"), "there is no window to see");
    world.shows(false, false);
    world.later(Duration::ZERO);
    world.scans();
    assert_eq!(world.pi(), ["openai 5"]);
    world.later(10 * MINUTE);
    assert!(!world.desk.is_at_work("PiUsage"), "nobody sees it");
    world.shows(false, true);
    world.later(Duration::ZERO);
    world.scans();
    world.later(Duration::from_secs(29));
    assert!(!world.desk.is_at_work("PiUsage"), "too soon");
    world.chats().put(format!("{SESSIONS}/site/2026_b.jsonl"), text(&[said(NOON, "openai", 7)]));
    world.later(Duration::from_secs(1));
    world.scans();
    assert_eq!(world.pi(), ["openai 12"]);
}

/// By hand it is looked at now, and whoever asks hears what it came to.
#[test]
fn pi_is_looked_at_by_hand() {
    let mut world = World::new(&["pi"]);
    world.chats().put(format!("{SESSIONS}/site/2026_a.jsonl"), text(&[said(NOON, "openai", 5)]));
    world.refreshes();
    world.later(Duration::ZERO);
    world.scans();
    assert_eq!(world.has_refreshed().len(), 1);
}

/// What Pi used elsewhere counts for nothing here, also if that look is still under way.
#[test]
fn a_look_into_another_folder_counts_for_nothing() {
    let mut world = World::new(&["pi"]);
    world.chats().put(format!("{SESSIONS}/site/2026_a.jsonl"), text(&[said(NOON, "openai", 5)]));
    world.chats().put("/home/ada/other/sessions/site/2026_b.jsonl", text(&[said(NOON, "anthropic", 7)]));
    world.shows(false, false);
    world.later(Duration::ZERO);
    world.desk.works("PiUsage");
    let other = Account { home: at("/home/ada/other"), ..account("pi") };
    world.desk.does(|cx| accounts_are(cx, vec![other]));
    world.scans();
    assert_eq!(world.pi(), ["anthropic 7"]);
}

/// A look that broke off keeps what was known, and says why.
#[test]
fn a_look_that_fails_keeps_the_sums() {
    let mut world = World::shown(&["pi"]);
    world.chats().put(format!("{SESSIONS}/site/2026_a.jsonl"), text(&[said(NOON, "openai", 5)]));
    world.later(Duration::ZERO);
    world.scans();
    world.chats().mode(SESSIONS, 0);
    world.later(Duration::from_secs(30));
    world.scans();
    assert_eq!(world.pi(), ["openai 5"]);
    let row = world.view().rows.remove(0);
    assert!(row.problem.is_some() && row.at == Some(Wall::at(NOON)), "{row:?}");
    world.chats().mode(SESSIONS, 0o755);
    world.later(Duration::from_secs(30));
    world.scans();
    assert!(world.view().rows[0].problem.is_none());
    // A new core looks again: nothing of it is kept.
    world.restarts(&["pi"]);
    assert!(world.view().rows.is_empty());
}

/// The user's helpers have names that are nobody's business elsewhere.
#[test]
fn elsewhere_a_role_has_only_a_number() {
    let mut world = World::shown(&["pi"]);
    let helper = |name: &str, tokens| (format!("{SESSIONS}/site/2026_a/{name}/run-0/session.jsonl"), text(&[json!({ "type": "session", "agentRole": name }), said(NOON, "openai", tokens)]));
    world.chats().put(format!("{SESSIONS}/site/2026_a.jsonl"), text(&[said(NOON, "openai", 5)]));
    for (path, text) in [helper("takeover-of-acme", 3), helper("deckhand.worker", 2)] {
        world.chats().put(path, text);
    }
    world.later(Duration::ZERO);
    world.scans();
    let names = |view: &UsageView| view.roles.iter().map(|it| it.role.as_ref().map_or("-".into(), Line::to_string)).collect::<Vec<_>>();
    let here = world.view();
    assert_eq!(names(&here), ["-", "takeover-of-acme", "deckhand.worker"]);
    let mut browser = world.desk.browser();
    let there = seen_by(&mut world.desk, &mut browser);
    assert_eq!(names(&there), ["-", "Role 1", "Role 2"]);
    assert_eq!(there.roles[1].month, here.roles[1].month);
}
