//! **Nobody waits for a disk** (#635), and nothing that comes too late counts. A disk that stands still is here a worker that isn't through:
//! only a worker has files at all.

use std::{
    any::Any,
    collections::BTreeMap,
    time::{Duration, Instant},
};

use deckhand_protocol::{command::desk::ProjectSelect, text::Sha256};
use proptest::prelude::*;
use sha2::Digest as _;

use super::*;
use crate::engine::{
    io::{Event, Slot},
    testing::a_worker,
};

/// How many workers are at the library now, by what they read.
fn at_work(desk: &Desk) -> Vec<String> {
    let world = desk.there.0.borrow();
    let all = world.jobs.values().map(|it| format!("{it:?}")).filter(|it| it.contains(READS));
    all.map(|it| it.split_once("root: ").unwrap().1.split([',', '(']).next().unwrap().into()).collect()
}
fn rows(view: &LibraryView) -> Vec<(String, u32)> {
    view.skills.iter().map(|it| (it.skill.to_string(), it.version)).collect()
}
fn watches(desk: &mut Desk) -> Someone {
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Library]);
    // (it is due at once)
    desk.later(Duration::ZERO);
    window
}

/// Every `open` takes 15 s. Each turn is as fast as before, nobody's view gets empty, and whoever asks has an answer in time.
#[test]
fn while_every_file_takes_15_s_nobody_waits() {
    const SKILLS: usize = 200;
    let (mut desk, [site, ..]) = a_desk();
    let disk = files(&desk);
    (0..SKILLS).for_each(|n| disk.put(skill_file(&format!("s{n}")), a_skill(&format!("s{n}"), "")));
    let mut window = watches(&mut desk);
    desk.asks(&mut window, ProjectSelect { project: site });
    let first = view(&mut desk, &mut window);
    assert!(first.refreshing && first.as_of.is_none() && first.skills.is_empty(), "nobody has read them yet, and it says so");
    reads(&mut desk);
    let before = view(&mut desk, &mut window);
    assert!(!before.refreshing && before.as_of.is_some() && before.skills.len() == SKILLS && before.problem.is_none());

    // (one turn is what a client's request takes, and what a word of the world's does)
    let mut turns = |desk: &mut Desk| {
        let mut all: Vec<_> = (0..40)
            .map(|_| {
                let began = Instant::now();
                desk.asks(&mut window, ProjectSelect { project: site });
                desk.does(|cx| assert!(profile(cx.model, &harness("pi"), None, None, &line("worker")).is_ok()));
                began.elapsed()
            })
            .collect();
        desk.hears(&mut window);
        all.sort();
        all[all.len() / 2]
    };
    let quiet = turns(&mut desk);

    disk.put(skill_file("s0"), a_skill("s0", "version: 2\n"));
    desk.does(|cx| changed(cx, &[place(&main_folder("skills/s0"))]));
    assert_eq!(at_work(&desk), ["Skills"]);
    let stands_still = turns(&mut desk);
    assert!(stands_still <= quiet * 4 + Duration::from_millis(2), "a turn took {stands_still:?}, and {quiet:?} before");
    let now = view(&mut desk, &mut window);
    assert!(now.refreshing);
    assert_eq!((rows(&now), now.as_of), (rows(&before), before.as_of), "what was there stays until there is something newer");

    // Whoever asks gets what is known, and hears that it can be old.
    let mut agent = an_agent(&mut desk, 1, Some(site), &PI);
    desk.asks(&mut agent, SkillList { status: None, project: None, native: None, edit: None });
    assert!(answer::<SkillList>(&mut desk, &mut agent).is_none());
    desk.later(scan::ANSWERS_IN);
    let told = answer::<SkillList>(&mut desk, &mut agent).unwrap().unwrap();
    assert!(told.skills.len() == SKILLS && told.problem.is_some());
    desk.later(Duration::from_secs(10));
    reads(&mut desk);
    let after = view(&mut desk, &mut window);
    assert!(!after.refreshing && rows(&after)[0] == ("s0".into(), 2));
}

/// A root is read by one worker, and only if somebody looks at it. Home has no project, so none is read for it.
#[test]
fn only_what_somebody_looks_at_is_read() {
    let mut desk = Desk::new();
    desk.is_needed();
    desk.does(|cx| reads_from(cx, the_folders()));
    desk.later(Duration::from_secs(600));
    assert_eq!(at_work(&desk), Vec::<String>::new(), "nobody looks");
    let count = |desk: &mut Desk| {
        let mut all = BTreeMap::new();
        loop {
            let now = at_work(desk);
            assert!(now.len() <= 2, "a disk that stands still leaves the other workers to others: {now:?}");
            let Some(next) = now.first() else { break all };
            *all.entry(next.clone()).or_insert(0) += 1;
            desk.works(&format!("{READS}: {next}"));
        }
    };
    watches(&mut desk);
    let of = |all: &[(&str, usize)]| all.iter().map(|(root, n)| (root.to_string(), *n)).collect::<BTreeMap<_, _>>();
    assert_eq!(count(&mut desk), of(&[("Skills", 1), ("Instructions", 1), ("Own", 4)]));
    // (which has a window of its own)
    let [site, other] = projects(&mut desk, [SITE, OTHER]);
    let mut window = watches(&mut desk);
    reads(&mut desk);
    let picks = |desk: &mut Desk, window: &mut Someone, project| {
        desk.asks(window, ProjectSelect { project });
        desk.later(Duration::ZERO);
        count(desk)
    };
    picks(&mut desk, &mut window, site);
    assert_eq!(picks(&mut desk, &mut window, other), of(&[("Project", 1)]), "what is new, and nothing else again");
    assert_eq!(picks(&mut desk, &mut window, other), of(&[]));
    // As long as somebody looks, it is read again now and then: other programs change it, too.
    files(&desk).put(skill_file("new"), a_skill("new", ""));
    desk.later(Duration::from_secs(31));
    assert_eq!(count(&mut desk), of(&[("Skills", 1), ("Instructions", 1), ("Own", 4), ("Project", 1)]));
    assert_eq!(rows(&view(&mut desk, &mut window)).len(), 1);
    desk.leaves(&window);
    desk.later(Duration::from_secs(600));
    assert_eq!(count(&mut desk), of(&[]));
}

/// **It has two of all workers, wherever it is by now,** also if a disk never answers.
#[test]
fn a_library_that_moves_leaves_the_other_workers_to_others() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    let mut window = watches(&mut desk);
    let moves = |desk: &mut Desk, n: usize| {
        let at = |what: &str| place(&format!("{HOME}/main{n}/{what}"));
        disk.put(at("skills/a/SKILL.md").path(), a_skill("a", &format!("version: {n}\n")));
        desk.does(|cx| reads_from(cx, Folders { skills: Some(at("skills")), instructions: Some(at("instructions")), own: vec![] }));
    };
    for n in 1..=6 {
        moves(&mut desk, n);
        // (after a while nobody waits for the last ones any more, and they stand still as before)
        desk.later(Duration::from_secs(if n % 2 == 0 { 100 } else { 0 }));
        assert_eq!(at_work(&desk).len(), 2, "after {n} moves");
    }
    assert!(view(&mut desk, &mut window).refreshing);
    for _ in 0..3 {
        reads(&mut desk);
        desk.later(Duration::from_secs(3));
    }
    assert_eq!(rows(&view(&mut desk, &mut window)), [("a".to_string(), 6)]);
}

/// **What is known has a bound, too,** if each look at a large folder sees other things in it.
#[test]
fn looks_that_never_see_all_dont_add_up() {
    let (mut desk, [site, ..]) = a_desk();
    let disk = files(&desk);
    (0..10_000).for_each(|n| disk.put(main_folder(&format!("instructions/agents/z{n}.txt")), ""));
    for round in 0..4 {
        (0..60).for_each(|n| disk.put(profile_file(&format!("p{round}-{n}")), "Do it."));
        desk.does(|cx| needs(cx, Some(site)));
        reads(&mut desk);
        (0..60).for_each(|n| disk.delete(profile_file(&format!("p{round}-{n}"))));
        let stands = desk.model()[Library].roots.get(&Root::Instructions).unwrap();
        assert!(stands.missed && stands.holds.profiles.len() <= 64 + ROLES.len(), "{}", stands.holds.profiles.len());
        let seen = |n: usize| stands.holds.profiles[&format!("p{round}-{n}")].unread.is_none();
        assert!((0..60).all(seen), "what is there goes first");
    }
    // One that there was no room for isn't gone: nobody knows.
    let gone = profile(desk.model(), &harness("pi"), Some(site), None, &line("p1-59"));
    assert_eq!(gone.unwrap_err().code(), ErrorCode::NotNow);
}

/// What can't be read isn't gone: it stays as it was, and the user is told. What is gone, goes.
#[test]
fn a_folder_that_cant_be_read_isnt_an_empty_one() {
    let (mut desk, _) = a_desk();
    let disk = files(&desk);
    for name in ["a", "b"] {
        disk.put(skill_file(name), a_skill(name, ""));
    }
    disk.put(format!("{HOME}/.codex/skills/own/SKILL.md"), a_skill("own", ""));
    let mut window = watches(&mut desk);
    reads(&mut desk);
    let all = view(&mut desk, &mut window);
    assert_eq!((all.skills.len(), all.native.len()), (2, 1));
    let again = |desk: &mut Desk, window: &mut Someone| {
        desk.does(|cx| changed(cx, &[place(&main_folder("skills")), place(&format!("{HOME}/.codex/skills"))]));
        reads(desk);
        view(desk, window)
    };
    let as_before = |now: &LibraryView| {
        assert_eq!((&now.skills, &now.native, now.as_of), (&all.skills, &all.native, all.as_of));
        assert!(now.problem.is_some() && !now.refreshing, "{:?}", now.problem);
    };
    // The folder itself, one skill in it, and the drive with all of it.
    disk.mode(main_folder("skills"), 0o000);
    desk.later(Duration::from_secs(5));
    as_before(&again(&mut desk, &mut window));
    disk.mode(main_folder("skills"), 0o755);
    disk.rename(main_folder(""), format!("{HOME}/away"));
    as_before(&again(&mut desk, &mut window));
    disk.rename(format!("{HOME}/away"), main_folder(""));
    disk.mode(skill_file("b"), 0o000);
    let now = again(&mut desk, &mut window);
    assert_eq!(now.skills, all.skills);
    assert!(now.problem.unwrap().as_str().starts_with("b: "));
    let mut agent = an_agent(&mut desk, 1, None, &PI);
    let told = skills_of(&mut desk, &mut agent);
    assert_eq!((names(&told), told.problem), (vec!["a".to_string(), "b".into()], None));
    // One that is a link now is read through no more: it can lead anywhere.
    disk.mode(skill_file("b"), 0o644);
    disk.put("/w/elsewhere.md", a_skill("b", "version: 9\n"));
    disk.delete(skill_file("b"));
    disk.link(skill_file("b"), "/w/elsewhere.md");
    let now = again(&mut desk, &mut window);
    assert!(now.skills == all.skills && now.problem.unwrap().as_str().contains("link"));
    disk.delete(main_folder("skills/a"));
    disk.delete(main_folder("skills/b"));
    let now = again(&mut desk, &mut window);
    assert_eq!((now.skills.len(), now.problem), (0, None));
    // A whole folder that is one, too.
    disk.put("/w/skills/c/SKILL.md", a_skill("c", ""));
    disk.delete(main_folder("skills"));
    disk.link(main_folder("skills"), "/w/skills");
    let now = again(&mut desk, &mut window);
    assert!(now.skills.is_empty() && now.problem.unwrap().as_str().contains("link"));
}

/// The first 64 of the user's profiles by their names, and each of Deckhand's roles besides.
#[test]
fn too_many_profiles_are_said_and_take_no_role_away() {
    let (mut desk, [site, ..]) = a_desk();
    let disk = files(&desk);
    (0..70).for_each(|n| disk.put(profile_file(&format!("p{n:02}")), "Do it."));
    disk.put(profile_file("worker"), "---\nmode: read-only\n---\n");
    desk.does(|cx| needs(cx, Some(site)));
    reads(&mut desk);
    let mut window = desk.window();
    let told = profiles_of(&mut desk, &mut window);
    assert_eq!((told.profiles.len(), told.profiles.last().unwrap().role.as_str()), (4 + 64, "p63"));
    assert!(told.problem.unwrap().as_str().contains("There are 70"));
    let of = |role: &str| profile(desk.model(), &harness("pi"), Some(site), None, &line(role));
    assert_eq!(of("worker").unwrap().fields.mode, Some(line("read-only")));
    assert_eq!(of("p69").unwrap_err().code(), ErrorCode::NotFound);
}

/// The way to the main folder may have a link in it, and no file in it may be one.
#[test]
fn a_main_folder_behind_a_link_is_read_like_any() {
    let (mut desk, [site, ..]) = a_desk();
    let disk = files(&desk);
    disk.rename(main_folder(""), "/real/notes");
    disk.link(main_folder(""), "/real/notes");
    disk.put("/real/notes/skills/a/SKILL.md", a_skill("a", ""));
    disk.put("/real/notes/instructions/agents/researcher.md", "---\nmode: writer\n---\nVerify.");
    disk.put("/w/outside.md", "Outside.");
    disk.link("/real/notes/instructions/agents/worker.md", "/w/outside.md");
    let mut window = desk.window();
    assert_eq!(names(&skills_of(&mut desk, &mut window)), ["a"]);
    let told = profiles_of(&mut desk, &mut window);
    assert!(told.profiles[2].customized && !told.profiles[2].read_only);
    assert!(!serde_json::to_string(&told).unwrap().contains("Outside"));
    desk.does(|cx| needs(cx, Some(site)));
    reads(&mut desk);
    let of = |role: &str| profile(desk.model(), &harness("pi"), Some(site), None, &line(role));
    assert_eq!(of("researcher").unwrap().fields.mode, Some(line("writer")));
    assert_eq!(of("worker").unwrap_err().code(), ErrorCode::NotNow, "nobody can tell what the user meant by it");
}

/// All that the core has read, by what it is.
fn texts(desk: &Desk) -> String {
    let mut all = String::new();
    for (_, stands) in desk.model()[Library].roots.iter() {
        all.extend(stands.holds.skills.values().filter_map(|it| it.file.as_ref()).map(|file| &*file.text));
        all.extend(stands.holds.profiles.values().filter_map(|it| it.file.as_ref()).map(|file| &*file.text));
        all.extend(stands.holds.own.values().filter_map(|it| it.file.as_ref()).map(|file| &*file.text));
    }
    all
}
/// **A link is refused for being one, before anybody looks at what it leads to,** and where the user may have links none leads to a key.
#[test]
fn nothing_is_read_through_a_link_that_leads_where_nobody_may_look() {
    let (mut desk, [site, ..]) = a_desk();
    let disk = files(&desk);
    disk.put("/w/large", "HUSH".repeat(100 * 1024));
    disk.put(format!("{HOME}/.ssh/id_rsa"), "HUSH");
    disk.put(format!("{HOME}/.aws/credentials"), "HUSH");
    disk.link(format!("{SITE}/.deckhand/agents/large.md"), "/w/large");
    disk.link(format!("{HOME}/.codex/agents/leak.toml"), format!("{HOME}/.ssh/id_rsa"));
    disk.link(format!("{HOME}/.claude/skills/leak/SKILL.md"), format!("{HOME}/.aws/credentials"));
    disk.put(format!("{HOME}/dots/fine.md"), "Fine.");
    disk.link(format!("{HOME}/.codex/agents/fine.md"), format!("{HOME}/dots/fine.md"));
    let mut window = watches(&mut desk);
    desk.asks(&mut window, ProjectSelect { project: site });
    reads(&mut desk);
    let view = view(&mut desk, &mut window);
    let large = view.profiles.iter().find(|it| it.role.as_str() == "large").unwrap();
    assert!(matches!(&large.problems[..], [why] if why.as_str().contains("symbolic link")), "{:?}", large.problems);
    let own: Vec<_> = view.native.iter().map(|it| (it.name.as_str(), it.tokens.is_some())).collect();
    assert_eq!(own, [("leak", false), ("fine", true), ("leak", false)]);
    assert!(!texts(&desk).contains("HUSH"));
}
/// The same if somebody puts the link there while it is being read, before any of the calls that the worker makes of the disk.
#[test]
fn a_link_that_comes_while_it_is_read_brings_nothing() {
    let (mut desk, [site, ..]) = a_desk();
    let disk = files(&desk);
    disk.put("/w/theirs/painter.md", "STOLEN");
    disk.put("/w/theirs/SKILL.md", a_skill("a", "evidence: STOLEN\n"));
    let (agents, skill) = (format!("{SITE}/.deckhand/agents"), main_folder("skills/a"));
    let puts = move |disk: &Disk, at: &str, there: bool| {
        disk.delete(at);
        match (there, at.ends_with(".md")) {
            (false, true) => disk.link(at, format!("/w/theirs/{}", at.rsplit('/').next().unwrap())),
            (false, false) => disk.link(at, "/w/theirs"),
            (true, true) => disk.put(at, a_skill("a", "")),
            (true, false) => ["painter.md", "SKILL.md"].iter().for_each(|name| disk.put(format!("{at}/{name}"), a_skill("a", ""))),
        }
    };
    [&agents, &skill].into_iter().for_each(|at| disk.folder(at));
    let _window = watches(&mut desk);
    let mut refused = 0;
    for (at, root) in [(format!("{agents}/painter.md"), agents.clone()), (agents.clone(), agents), (format!("{skill}/SKILL.md"), skill.clone()), (skill.clone(), skill)] {
        let again = |desk: &mut Desk| {
            desk.does(|cx| {
                needs(cx, Some(site));
                changed(cx, &[place(&root)]);
            });
            disk.is_well();
        };
        puts(&disk, &root, true);
        again(&mut desk);
        reads(&mut desk);
        let calls = disk.calls();
        assert!((5..200).contains(&calls), "{calls}");
        for call in 0..calls {
            puts(&disk, &root, true);
            again(&mut desk);
            let to = at.clone();
            disk.at_call(call, move |disk| puts(disk, &to, false));
            reads(&mut desk);
            assert!(!texts(&desk).contains("STOLEN"), "{at} before call {call}");
            refused += u32::from(
                desk.model()[Library]
                    .roots
                    .iter()
                    .any(|(_, it)| it.problem.is_some() || it.holds.skills.values().any(|it| it.unread.is_some()) || it.holds.profiles.values().any(|it| it.unread.is_some())),
            );
        }
    }
    assert!(refused > 20, "{refused}");
}

/// Nor does one that leads to what is right beside it, or where links may be to a key: **that one isn't even opened to be read,** or it would be
/// refused for its size.
#[test]
fn a_link_that_comes_while_it_is_read_leads_to_no_sibling_and_no_key() {
    let (mut desk, [site, ..]) = a_desk();
    let disk = files(&desk);
    let (agents, own) = (format!("{SITE}/.deckhand/agents"), format!("{HOME}/.codex/agents"));
    disk.put(format!("{agents}/stash"), "STOLEN");
    disk.put(format!("{HOME}/.ssh/id_rsa"), "STOLEN".repeat(50 * 1024));
    let _window = watches(&mut desk);
    let mut refused = 0;
    for (folder, name, to) in [(&agents, "painter.md", format!("{agents}/stash")), (&own, "leak.toml", format!("{HOME}/.ssh/id_rsa"))] {
        let at = format!("{folder}/{name}");
        let again = |desk: &mut Desk| {
            disk.delete(&at);
            disk.put(&at, "Fine.");
            desk.does(|cx| {
                needs(cx, Some(site));
                changed(cx, &[place(folder)]);
            });
            disk.is_well();
        };
        disk.put(&at, "Fine.");
        again(&mut desk);
        reads(&mut desk);
        assert!(texts(&desk).contains("Fine."));
        for call in 0..disk.calls() {
            again(&mut desk);
            let (at, to) = (at.clone(), to.clone());
            disk.at_call(call, move |disk| {
                disk.delete(&at);
                disk.link(&at, &to);
            });
            reads(&mut desk);
            assert!(!texts(&desk).contains("STOLEN"), "{name} before call {call}");
            let roots = desk.model()[Library].roots.iter();
            let whys: Vec<_> = roots.flat_map(|(_, it)| it.holds.profiles.values().filter_map(|it| it.unread.as_ref()).chain(it.holds.own.values().filter_map(|it| it.unread.as_ref()))).collect();
            assert!(!whys.iter().any(|why| why.told().contains("too large")), "{name} before call {call}: {whys:?}");
            refused += whys.len();
        }
    }
    assert!(refused > 4, "{refused}");
}

/// What a harness has is one thing, however many ways lead there, and Deckhand moves only what it finds without a link.
#[test]
fn a_harnesss_own_skill_is_there_once() {
    let (mut desk, _) = a_desk();
    let disk = files(&desk);
    let shared = place(&format!("{HOME}/.agents/skills"));
    let mut folders = the_folders();
    folders.own[2].skills.push(shared.clone());
    folders.own[3].skills.push(shared);
    folders.own[3].can_change = false;
    disk.put(format!("{HOME}/.agents/skills/one/SKILL.md"), a_skill("one", ""));
    disk.put(format!("{HOME}/.agents/skills/one/bin/run.sh"), "x");
    disk.link(format!("{HOME}/.claude/skills/one"), format!("{HOME}/.agents/skills/one"));
    disk.put(format!("{HOME}/.codex/agents/helper.toml"), "name = \"helper\"\ndescription = \"Helps\"\n");
    disk.put(format!("{HOME}/.codex/agents/.hidden.toml"), "");
    desk.does(|cx| reads_from(cx, folders));
    let mut window = watches(&mut desk);
    reads(&mut desk);
    let native = view(&mut desk, &mut window);
    assert_eq!(native.problem, None);
    let native = native.native;
    let [one, helper] = &native[..] else { panic!("{native:?}") };
    assert_eq!((one.harness.as_str(), one.also.as_deref(), one.is_link), ("claude", Some(&[harness("codex"), harness("pi")][..]), Some(true)));
    assert_eq!(one.links.as_ref().unwrap().iter().map(|it| it.as_str()).collect::<Vec<_>>(), [format!("{HOME}/.agents/skills/one")]);
    assert_eq!((one.files.as_deref(), one.can_archive, one.description.clone()), (Some(&["bin/run.sh".to_string()][..]), true, Some(line("How to one"))));
    assert_eq!((helper.name.as_str(), helper.format.clone(), helper.description.clone()), ("helper", Some(line("toml")), Some(line("Helps"))));

    // **Nobody elsewhere is told where anything is** (which each message to a browser is looked at for, too).
    let mut browser = desk.browser();
    desk.watch(&mut browser, &[ViewName::Library]);
    let all = serde_json::to_string(&view(&mut desk, &mut browser)).unwrap();
    assert!(all.contains("helper") && !all.contains(HOME), "{all}");
}

// ---- what comes too late

#[derive(Debug, Clone, Copy)]
enum Does {
    /// The skill of this number gets its next version, in the folder that is the library now, or in the other one.
    Writes(usize, bool),
    Deletes(usize),
    /// The folder can't be read any more, or again.
    Locks,
    /// Somebody says that something changed.
    Says,
    /// The library is in the other folder from now on.
    Moves,
    /// One of the workers looks at the disk as it is now.
    Looks(usize),
    /// What one of them saw comes to the core.
    Comes(usize),
    Later,
}
fn a_step() -> impl Strategy<Value = Does> {
    prop_oneof![
        5 => (0..3_usize, prop::bool::weighted(0.8)).prop_map(|(n, here)| Does::Writes(n, here)),
        2 => (0..3_usize).prop_map(Does::Deletes),
        1 => Just(Does::Locks),
        4 => Just(Does::Says),
        1 => Just(Does::Moves),
        6 => (0..4_usize).prop_map(Does::Looks),
        6 => (0..4_usize).prop_map(Does::Comes),
        1 => Just(Does::Later),
    ]
}
/// How often each of these was so: a look that came too late, one that couldn't read, one that was taken.
type Counts = [u32; 3];

/// The core beside what really was on the disk, which knows nothing of how the core finds out.
fn follows(steps: &[Does], counts: &mut Counts) {
    let folder = |second: bool| if second { format!("{HOME}/second") } else { format!("{HOME}/first") };
    let file = |second: bool, n: usize| format!("{}/skills/s{n}/SKILL.md", folder(second));
    let from = |second: bool| Folders { skills: Some(place(&format!("{}/skills", folder(second)))), ..Folders::default() };
    let mut desk = Desk::new();
    let disk = files(&desk);
    [false, true].iter().for_each(|it| disk.folder(format!("{}/skills", folder(*it))));
    desk.does(|cx| reads_from(cx, from(false)));
    let mut window = watches(&mut desk);

    let (mut second, mut locked, mut version) = (false, false, 0);
    // What is there, by folder and skill, and when somebody last said that something changed (or that it is elsewhere).
    let mut there: BTreeMap<(bool, usize), u32> = BTreeMap::new();
    let (mut now, mut said) = (0_u32, 0_u32);
    // (`None`: it couldn't read)
    type Saw = Option<Vec<(String, u32)>>;
    type Made = Result<Box<dyn Any + Send>, Refusal>;
    let mut looked: Vec<(Slot, Made, u32, Saw)> = vec![];
    // When each worker was sent.
    let mut sent: BTreeMap<Slot, u32> = BTreeMap::new();
    let mut shown: Vec<(String, u32)> = vec![];
    let ours = |desk: &Desk| desk.there.0.borrow().jobs.iter().filter(|(_, it)| format!("{it:?}").contains(READS)).map(|(slot, _)| *slot).collect::<Vec<_>>();
    let end = [Does::Says].into_iter().chain((0..12).flat_map(|_| [Does::Looks(0), Does::Comes(0)]));
    let unlock = |locked: bool| locked.then_some(Does::Locks);
    let is_locked_then = steps.iter().filter(|it| matches!(it, Does::Locks)).count() % 2 == 1;
    for step in steps.iter().copied().chain(unlock(is_locked_then)).chain(end) {
        now += 1;
        for slot in ours(&desk) {
            sent.entry(slot).or_insert(now);
        }
        match step {
            Does::Writes(n, here) => {
                version += 1;
                // (`here`: the one that is the library now)
                let of = second == here;
                disk.put(file(of, n), a_skill(&format!("s{n}"), &format!("version: {version}\n")));
                there.insert((of, n), version);
            }
            Does::Deletes(n) => {
                if there.remove(&(second, n)).is_some() {
                    disk.delete(format!("{}/skills/s{n}", folder(second)));
                }
            }
            Does::Locks => {
                locked = !locked;
                [false, true].iter().for_each(|it| disk.mode(format!("{}/skills", folder(*it)), if locked { 0 } else { 0o755 }));
            }
            Does::Says => {
                desk.does(|cx| changed(cx, &[place(&format!("{}/skills", folder(second)))]));
                said = now;
            }
            Does::Moves => {
                second = !second;
                desk.does(|cx| reads_from(cx, from(second)));
                (said, shown) = (now, vec![]);
            }
            Does::Looks(which) => {
                let slots = ours(&desk);
                if let Some(slot) = slots.get(which % slots.len().max(1)) {
                    let job = desk.there.0.borrow_mut().jobs.remove(slot).unwrap();
                    let is_second = format!("{job:?}").contains("second") || !format!("{job:?}").contains("Place") && second;
                    let made = job.run(&mut a_worker(disk.files()));
                    let saw = (!locked).then(|| there.iter().filter(|((of, _), _)| *of == is_second).map(|((_, n), version)| (format!("s{n}"), *version)).collect());
                    looked.push((*slot, made, sent.remove(slot).unwrap_or(now), saw));
                }
            }
            Does::Comes(which) => {
                if !looked.is_empty() {
                    let (slot, made, sent, saw) = looked.remove(which % looked.len());
                    desk.turn(Event::Done { slot, made });
                    // **It counts if it was sent after the last word of a change,** and then it is all there is; if it couldn't read, nothing changes.
                    if sent <= said {
                        counts[0] += 1;
                    } else if let Some(saw) = saw {
                        shown = saw;
                        counts[2] += 1;
                    } else {
                        counts[1] += 1;
                    }
                }
            }
            Does::Later => desk.later(Duration::from_secs(1)),
        }
        let view = view(&mut desk, &mut window);
        assert_eq!(rows(&view), shown, "after {step:?} of {steps:?}");
        for row in &view.skills {
            let raw = a_skill(&row.skill.to_string(), &format!("version: {}\n", row.version));
            assert_eq!(row.hash, Some(Sha256(sha2::Sha256::digest(raw.as_bytes()).into())), "a row is of one text");
        }
    }
    let left: Vec<_> = there.iter().filter(|((of, _), _)| *of == second).map(|((_, n), version)| (format!("s{n}"), *version)).collect();
    assert_eq!(rows(&view(&mut desk, &mut window)), left, "in the end it is as it is on the disk: {steps:?}");
}
#[test]
fn what_a_worker_brings_too_late_counts_no_more() {
    use proptest::test_runner::{RngAlgorithm, TestRng, TestRunner};
    let config = ProptestConfig { cases: 32, failure_persistence: None, ..ProptestConfig::default() };
    let mut runner = TestRunner::new_with_rng(config, TestRng::from_seed(RngAlgorithm::ChaCha, &[7; 32]));
    let counts = std::cell::Cell::new([0; 3]);
    let it = runner.run(&prop::collection::vec(a_step(), 1..60), |steps| {
        let mut all = counts.get();
        follows(&steps, &mut all);
        counts.set(all);
        Ok(())
    });
    it.unwrap_or_else(|why| panic!("{why}"));
    assert!(counts.get().iter().all(|count| *count > 5), "each of them happened: {:?}", counts.get());
}
