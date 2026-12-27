//! Cores that come and go, and what each of them finds of the terminals of the one before.

use std::{path::Path, time::Duration};

use deckhand_protocol::{
    command::desk::SettingSet,
    error::{ErrorCode, Refusal},
    settings::Setting,
    text::Line,
};

use super::*;
use crate::{
    engine::{
        Handle,
        ends::Ending,
        io::Event,
        testing::{Desk, Ends, HOME},
    },
    terminal::{
        checkpoint::tests::{FOLDER, file, is_due, keeps},
        child::tests::{begins_again, rows},
        viewers::tests::{Page, SIZE, Stage, TAB, assert_same},
        vt::tests as emulator,
    },
};

/// A test does itself what is at the drive.
fn waits(stage: &Stage, does: bool) {
    stage.desk.there.0.borrow_mut().screens_wait = does;
}
fn is_at(stage: &Stage) -> String {
    stage.desk.there.0.borrow().jobs.values().map(|job| format!("{job:?}")).find(|job| job.starts_with("AtDrive(")).unwrap_or_default()
}
/// The terminal that is read back now.
fn reads_back(stage: &Stage) -> Option<u64> {
    is_at(stage).strip_prefix("AtDrive(ReadBack(ChildKey(")?.split(')').next()?.parse().ok()
}
/// What is at the drive is done, and what follows from it.
fn step(stage: &mut Stage) {
    stage.desk.works("AtDrive(");
    stage.desk.later(Duration::ZERO);
    stage.desk.holder(|holder| holder.reads_all());
}
fn new_core(stage: &mut Stage) {
    stage.desk.restart(Ends::Killed);
    stage.desk.attaches();
    (1..=stage.count()).for_each(|n| stage.shows(n, Some(n), false));
    stage.desk.holder(|holder| holder.reads_all());
}
fn is_lost(stage: &Stage, n: u64) -> bool {
    let rows = rows(&stage.screen(n).vt).join("");
    assert!(rows.contains("are missing here") != rows.contains(&format!("screen {n}")), "{rows}");
    rows.contains("are missing here")
}
/// So many terminals, each with a picture. The last one printed last.
fn some(count: u64) -> Stage {
    let mut stage = Stage::new();
    for n in 1..=count {
        if n > 1 {
            stage.starts(n, SIZE);
            stage.shows(n, Some(n), false);
        }
        stage.prints(n, format!("screen {n}\r\n").as_bytes());
        keeps(&mut stage, n);
    }
    stage
}
/// Finishes everything.
fn all_come_back(stage: &mut Stage) {
    waits(stage, false);
    while !is_at(stage).is_empty() {
        step(stage);
    }
    stage.desk.later(Duration::from_secs(5));
}

/// Two cores in a row die while they read back, of something else. Only the two terminals that they were at lose their screens, and that
/// once: the next pictures take the place of what a core has died over.
#[test]
fn a_core_that_dies_costs_the_one_terminal_that_it_was_at() {
    let mut stage = some(4);
    waits(&stage, true);
    let mut at = vec![];
    for _ in 0..2 {
        new_core(&mut stage);
        step(&mut stage);
        while reads_back(&stage).is_some_and(|key| at.contains(&key)) {
            step(&mut stage);
        }
        at.push(reads_back(&stage).unwrap());
        stage.desk.works("AtDrive(");
    }
    for round in 0..2 {
        new_core(&mut stage);
        all_come_back(&mut stage);
        for n in 1..=4 {
            assert_eq!(is_lost(&stage, n), at.contains(&stage.key(n).get()), "{n}, round {round}");
            assert!(file(&stage, n, ".tried").is_none() && file(&stage, n, "").is_some());
        }
        waits(&stage, true);
    }
    assert_eq!(at.len(), 2);
}
/// It can be the output after the picture, too: only once all is read that was sent before is it over.
#[test]
fn a_core_that_dies_over_the_output_since_then_costs_it_as_well() {
    for has_read in [false, true] {
        let mut stage = some(1);
        stage.prints(1, b"and more");
        waits(&stage, true);
        stage.desk.restart(Ends::Killed);
        stage.desk.attaches();
        for _ in 0..2 {
            stage.desk.works("AtDrive(");
            stage.desk.later(Duration::ZERO);
        }
        assert!(stage.desk.model()[Terminals].returns.is_empty() && is_at(&stage).is_empty());
        if has_read {
            stage.desk.holder(|holder| holder.reads_all());
            step(&mut stage);
        }
        waits(&stage, false);
        begins_again(&mut stage);
        assert_eq!(is_lost(&stage, 1), !has_read);
    }
}
/// A core that dies while it reads one back has to leave word of it. Where it can't, nothing of what was there is read, with a picture or
/// without: not even once. What comes after that is shown, and kept.
#[test]
fn what_the_next_core_couldnt_be_told_of_isnt_read_again() {
    for (what, has_picture) in [("a full disk", false), ("a folder that nobody may write to", true), ("no worker", false), ("no worker", true)] {
        let mut stage = if has_picture { some(1) } else { Stage::new() };
        if !has_picture {
            stage.prints(1, b"screen 1\r\n");
        }
        let disk = stage.desk.there.0.borrow().files.clone();
        disk.folder(FOLDER);
        match what {
            "a full disk" => disk.has_room(Some(0)),
            "no worker" => waits(&stage, true),
            _ => disk.mode(FOLDER, 0o500),
        }
        new_core(&mut stage);
        if what == "no worker" {
            step(&mut stage);
            assert!(reads_back(&stage).is_some());
            let slot = *stage.desk.there.0.borrow().jobs.iter().find(|(_, job)| format!("{job:?}").starts_with("AtDrive(")).unwrap().0;
            stage.desk.there.0.borrow_mut().jobs.remove(&slot);
            stage.desk.turn(Event::Done { slot, made: Err(Refusal::new(ErrorCode::Timeout, "Nobody had time.")) });
            waits(&stage, false);
        }
        all_come_back(&mut stage);
        assert!(is_lost(&stage, 1), "{what}, {has_picture}");
        assert_eq!(stage.desk.there.0.borrow().notes.iter().filter(|line| line.contains("isn't read back")).count(), 1, "{what}");
        disk.has_room(None);
        disk.mode(FOLDER, 0o700);
        stage.prints(1, b"goes on");
        keeps(&mut stage, 1);
        begins_again(&mut stage);
        assert!(is_lost(&stage, 1) && rows(&stage.screen(1).vt).last().unwrap().ends_with("goes on"), "{what}, {has_picture}");
    }
}
/// A folder on the way there can be a link: `/tmp` on a Mac, or the user's own `~/.local/state`. All that is done with the files works there.
#[test]
fn a_link_on_the_way_to_the_files_changes_nothing() {
    let mut stage = Stage::new();
    let disk = stage.desk.there.0.borrow().files.clone();
    if disk.thing("/run/deckhand").is_some() {
        disk.delete("/run/deckhand");
    }
    disk.folder("/elsewhere/deckhand");
    disk.link("/run/deckhand", "/elsewhere/deckhand");
    stage.starts(2, SIZE);
    for n in 1..=2 {
        stage.prints(n, format!("screen {n}\r\n").as_bytes());
        keeps(&mut stage, n);
    }
    disk.put(format!("{FOLDER}/99"), "?");
    {
        // (so nobody but its picture has it)
        let (children, holder) = ([1, 2].map(|n| stage.key(n)), &mut stage.desk.there.0.borrow_mut().holder);
        holder.output_held = Some(0);
        children.iter().for_each(|child| holder.prints(*child, b""));
    }
    begins_again(&mut stage);
    assert!((1..=2).all(|n| !is_lost(&stage, n) && file(&stage, n, "").is_some() && file(&stage, n, ".tried").is_none()));
    assert_eq!(disk.tree(FOLDER).len(), 2, "what is nobody's went");
    stage.closes(1);
    stage.desk.later(Duration::ZERO);
    assert_eq!(disk.tree(FOLDER).len(), 1, "and so did that of a tab that closed");
}
/// Wherever a core is killed before a change at the drive, the next one finds the picture, or the one before.
#[test]
fn killed_at_any_step_at_the_drive() {
    let mut killed = [0, 0];
    for (what, is_kept) in [(0, true), (1, false)] {
        for after in 0..8 {
            let mut stage = some(1);
            if is_kept {
                stage.prints(1, b"and more");
                waits(&stage, true);
                is_due(&mut stage, 1);
                stage.desk.later(Duration::from_secs(1));
            } else {
                waits(&stage, true);
                new_core(&mut stage);
                step(&mut stage);
                assert!(reads_back(&stage).is_some());
            }
            stage.desk.there.0.borrow().files.steps().dies_in_all(after);
            let cores = stage.desk.cores();
            stage.desk.works("AtDrive(");
            stage.desk.there.0.borrow().files.steps().forget();
            if stage.desk.cores() == cores {
                break;
            }
            waits(&stage, false);
            begins_again(&mut stage);
            all_come_back(&mut stage);
            killed[what] += 1;
            assert!(!is_lost(&stage, 1), "{what}, {after}");
        }
    }
    assert!(killed.iter().all(|times| *times > 0), "{killed:?}");
}
/// First whoever has somebody in front of them, and then as they last printed. Until its turn has come a terminal isn't empty: whoever looks
/// is shown nothing, and can say why.
#[test]
fn whoever_is_looked_at_comes_back_first() {
    let mut stage = some(4);
    waits(&stage, true);
    let before = emulator::screen(stage.screen(1).vt.terminal());
    new_core(&mut stage);
    step(&mut stage);
    let mut order = vec![reads_back(&stage).unwrap()];
    let mut page = Page::window(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    let is_coming_back = |stage: &Stage, n| stage.desk.model()[Terminals].is_coming_back(stage.key(n));
    assert!((1..=4).all(|n| is_coming_back(&stage, n)) && page.vt.is_none() && page.heard.is_empty() && page.channel.is_none());
    while !is_at(&stage).is_empty() {
        step(&mut stage);
        order.extend(reads_back(&stage));
    }
    assert_eq!(order, [4, 1, 3, 2].map(|n| stage.key(n).get()));
    page.settles(&mut stage);
    assert_same(&stage.screen(1).vt, &page, "it is there");
    assert!(!is_coming_back(&stage, 1));
    emulator::assert_lines(&emulator::screen(stage.screen(1).vt.terminal()), &before, "as before");
}
/// Whoever has printed little has no picture, and all that it shows comes from the holder. Until that is there, whoever looks is shown nothing:
/// neither an empty terminal nor half of one.
#[test]
fn nobody_is_shown_a_terminal_before_all_is_read_that_was_there() {
    for has_picture in [false, true] {
        let mut stage = if has_picture { some(1) } else { Stage::new() };
        stage.prints(1, b"and more");
        let before = emulator::screen(stage.screen(1).vt.terminal());
        stage.desk.restart(Ends::Killed);
        stage.desk.attaches();
        stage.shows(TAB, Some(1), false);
        let mut page = Page::window(&mut stage, TAB);
        page.attaches();
        // (what is asked of the holder isn't read yet)
        page.settles(&mut stage);
        stage.desk.later(Duration::from_secs(1));
        page.settles(&mut stage);
        assert!(stage.desk.model()[Terminals].returns.is_empty() && stage.desk.model()[Terminals].is_coming_back(stage.key(1)));
        assert!(page.channel.is_none() && page.vt.is_none() && page.heard.is_empty(), "{has_picture}: {:?}", page.heard);
        stage.desk.holder(|holder| holder.reads_all());
        page.settles(&mut stage);
        assert_same(&stage.screen(1).vt, &page, "it is there");
        assert_eq!(page.pictures, 1);
        emulator::assert_lines(&emulator::screen(stage.screen(1).vt.terminal()), &before, "as before");
    }
}
/// The link goes while one waits for what only the holder has. All others come back without it, if their pictures have everything, and that
/// one does with the next link.
#[test]
fn a_lost_link_holds_up_nobody_whose_picture_is_whole() {
    // (where the first one is then: at the drive, back from there, or waiting for the holder)
    for steps in 0..3 {
        let mut stage = some(3);
        stage.prints(1, b"and more");
        waits(&stage, true);
        stage.desk.restart(Ends::Killed);
        stage.shows(TAB, Some(1), false);
        let mut page = Page::window(&mut stage, TAB);
        page.attaches();
        page.settles(&mut stage);
        stage.desk.attaches();
        step(&mut stage);
        assert_eq!(reads_back(&stage), Some(stage.key(1).get()), "it is looked at");
        if steps > 0 {
            stage.desk.works("AtDrive(");
        }
        if steps > 1 {
            stage.desk.later(Duration::ZERO);
        }
        stage.desk.cuts(0);
        all_come_back(&mut stage);
        let is_there = |stage: &Stage, n| !stage.desk.model()[Terminals].is_coming_back(stage.key(n));
        assert_eq!([1, 2, 3].map(|n| is_there(&stage, n)), [false, true, true], "{steps}");
        assert!(!is_lost(&stage, 2) && !is_lost(&stage, 3));
        assert!(file(&stage, 1, "").is_some() && file(&stage, 1, ".tried").is_none(), "nobody dies over it meanwhile");
        // (nobody can type into those either, and the holder's own words of them are old)
        assert!([2, 3].iter().all(|n| !stage.screen(*n).typing.listens));
        stage.desk.attaches();
        stage.desk.holder(|holder| holder.reads_all());
        assert!((1..=3).all(|n| is_there(&stage, n) && !is_lost(&stage, n) && stage.screen(n).typing.listens), "{steps}");
        assert_eq!(rows(&stage.screen(1).vt), ["screen 1", "and more"]);
    }
}
/// A core that ends as it should has died over nothing: whatever it was reading back, the next one finds.
#[test]
fn an_orderly_end_puts_back_what_was_set_aside() {
    for (phase, is_linked) in [(0, true), (1, true), (2, true), (0, false), (1, false), (2, false)] {
        let mut stage = some(2);
        if phase == 2 {
            // Extra output after snapshot so Terminal 1 is mid-replay (read < told) when the core ends.
            stage.prints(1, b"more after snapshot\r\n");
        }
        waits(&stage, true);
        new_core(&mut stage);
        step(&mut stage);
        if phase >= 1 {
            stage.desk.works("AtDrive(");
        }
        if phase == 2 {
            // Place the snapshot while still waiting for holder output (read < told).
            stage.desk.later(Duration::from_millis(1));
        }
        if !is_linked {
            stage.desk.cuts(0);
        }
        stage.desk.core.end(Ending::Quit);
        while stage.desk.core.keeps_screens().is_some() {
            stage.desk.works("AtDrive(");
        }
        assert!([1, 2].iter().all(|n| file(&stage, *n, "").is_some() && file(&stage, *n, ".tried").is_none()), "{phase}, {is_linked}");
        waits(&stage, false);
        begins_again(&mut stage);
        assert!(!is_lost(&stage, 1) && !is_lost(&stage, 2), "{phase}, {is_linked}");
    }
}
/// What stands between the picture and the holder's end is said, in its place. Files of others go, and one that can't be read is as good as
/// none.
#[test]
fn what_is_missing_and_what_isnt_ours() {
    for is_broken in [false, true] {
        let mut stage = some(1);
        let child = stage.key(1);
        let disk = stage.desk.there.0.borrow().files.clone();
        ["99", "99.tried", "0", "x", "1.tmp-0123456789abcdef"].iter().for_each(|name| disk.put(format!("{FOLDER}/{name}"), "?"));
        if is_broken {
            disk.put(format!("{FOLDER}/{}", child.get()), "broken");
        }
        {
            let holder = &mut stage.desk.there.0.borrow_mut().holder;
            holder.output_held = Some(10);
            holder.prints(child, b"nobody ever reads this\r\n1234567890");
        }
        begins_again(&mut stage);
        let line = |count| [format!("[Deckhand: {count} B of the output are missin"), "g here]".into(), "1234567890".into()];
        let all = if is_broken { line(34).to_vec() } else { [vec!["screen 1".to_string(), String::new()], line(24).to_vec()].concat() };
        assert_eq!(rows(&stage.screen(1).vt).iter().skip_while(|row| row.is_empty()).cloned().collect::<Vec<_>>(), all);
        assert_eq!(disk.tree(FOLDER).len(), usize::from(!is_broken), "{:?}", disk.tree(FOLDER));
    }
}
/// What couldn't be removed goes with the next link, also if that is to the same holder.
#[test]
fn what_isnt_ours_goes_with_each_link() {
    let mut stage = some(1);
    let disk = stage.desk.there.0.borrow().files.clone();
    for name in ["98", "99"] {
        disk.put(format!("{FOLDER}/{name}"), "?");
        stage.desk.cuts(0);
        stage.desk.attaches();
        stage.desk.later(Duration::ZERO);
        assert_eq!(disk.tree(FOLDER).len(), 1, "{:?}", disk.tree(FOLDER));
    }
}
/// One that has only just begun and has no picture yet has printed later than those with an older one.
#[test]
fn whoever_only_just_began_comes_back_before_older_pictures() {
    let mut stage = some(2);
    stage.desk.later(Duration::from_secs(60));
    stage.starts(3, SIZE);
    stage.shows(3, Some(3), false);
    stage.prints(3, b"screen 3\r\n");
    waits(&stage, true);
    new_core(&mut stage);
    let mut order = vec![];
    while !is_at(&stage).is_empty() {
        order.extend(reads_back(&stage));
        step(&mut stage);
    }
    assert_eq!(order, [3, 2, 1].map(|n| stage.key(n).get()));
}
/// The size and the colours are those of now, and its program is told of each once. How it ended stands there once, too.
#[test]
fn it_comes_back_as_it_is_now() {
    let mut stage = some(1);
    let mut page = Page::window(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    page.gets_keyboard(true);
    page.settles(&mut stage);
    stage.prints(1, b"\x1b[?2031h\x1b[?2048ha line that is so long that it needs a second row");
    keeps(&mut stage, 1);
    waits(&stage, true);
    page.has_room_for(60, 12);
    page.settles(&mut stage);
    stage.desk.does(|cx| _ = SettingSet { setting: Setting::Theme(Line::cleaned("warm")) }.run(cx).unwrap());
    stage.desk.later(Duration::ZERO);
    stage.reads_input(1, usize::MAX);
    let (told, before) = (stage.got(1), emulator::screen(stage.screen(1).vt.terminal()));
    assert!(told.ends_with(b"\x1b[?997;1n"));
    waits(&stage, false);
    begins_again(&mut stage);
    emulator::assert_lines(&emulator::screen(stage.screen(1).vt.terminal()), &before, "as it was");
    stage.reads_input(1, usize::MAX);
    assert_eq!(String::from_utf8(stage.got(1)[told.len()..].to_vec()).unwrap(), "\x1b[?997;1n", "of its size it knows");
    stage.prints(1, b"\x1b]11;?\x07");
    stage.reads_input(1, usize::MAX);
    let bg = Look::now(stage.desk.model()).bg;
    assert!(stage.got(1).ends_with(format!("\x1b]11;rgb:{0:02x}{0:02x}/{1:02x}{1:02x}/{2:02x}{2:02x}\x07", bg.r, bg.g, bg.b).as_bytes()));

    let child = stage.key(1);
    stage.desk.holder(|holder| vec![holder.ends(child, Some(0))]);
    keeps(&mut stage, 1);
    begins_again(&mut stage);
    assert_eq!(rows(&stage.screen(1).vt).iter().filter(|row| row.contains("[process exited: code 0]")).count(), 1);
}

// ---- a reference that saw every byte

struct Dice(u64);
impl Dice {
    fn below(&mut self, end: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % end
    }
}
/// What a program prints, always the same for a seed: real programs' output, cut anywhere.
struct Output {
    dice: Dice,
    corpus: Vec<(&'static str, Vec<u8>)>,
}
impl Output {
    fn new(seed: u64) -> Self {
        // (not what sets margins: a picture loses one thing there, `vt::tests::a_picture_loses`. And no links: one that a cut leaves open covers
        // whole screens, and how many cells with one the library remembers depends on how its memory has grown)
        let has_link = |text: &[u8]| text.windows(4).any(|it| it == b"\x1b]8;");
        let mut corpus = emulator::corpus();
        corpus.retain(|(name, text)| !["state", "top", "vim"].contains(name) && !has_link(text));
        assert!(corpus.len() >= 5, "{}", corpus.len());
        Self { dice: Dice(seed), corpus }
    }
    fn next(&mut self) -> Vec<u8> {
        let text = &self.corpus[self.dice.below(self.corpus.len() as u64) as usize].1;
        let from = self.dice.below(text.len() as u64) as usize;
        let count = 1 + self.dice.below(6_000) as usize;
        text[from..text.len().min(from + count)].to_vec()
    }
}
/// What the holder keeps here.
const HELD: usize = 100 << 10;
/// The terminal is what one is that has read all of it.
fn is_whole(stage: &Stage, all: &[u8], what: &str) {
    let mut whole = Vt::new(SIZE, &Look::of("deckhand", false)).unwrap();
    all.chunks(16 << 10).for_each(|piece| _ = whole.feed(piece, Read::Again, deckhand_protocol::text::Wall::at(0)));
    let [is, should] = [&stage.screen(1).vt, &whole].map(|vt| emulator::newest(vt.terminal(), 100));
    emulator::assert_lines(&is, &should, what);
    assert_eq!(stage.screen(1).vt.marks().count(), whole.marks().count());
}
/// Killed at any moment between two steps, and in the middle of keeping a picture.
#[test]
fn after_a_crash_its_screen_is_that_of_one_that_saw_every_byte() {
    let mut from_a_picture = 0;
    for seed in 0..8 {
        let mut stage = Stage::new();
        stage.desk.there.0.borrow_mut().holder.output_held = Some(HELD);
        let (mut output, mut all) = (Output::new(seed), vec![]);
        for _ in 0..2 {
            waits(&stage, true);
            for _ in 0..10 + output.dice.below(25) {
                let piece = output.next();
                stage.prints(1, &piece);
                all.extend(piece);
                match output.dice.below(4) {
                    0 => is_due(&mut stage, 1),
                    1 if !is_at(&stage).is_empty() => stage.desk.works("AtDrive("),
                    _ => stage.desk.later(Duration::from_secs(1)),
                }
            }
            if !is_at(&stage).is_empty() {
                stage.desk.there.0.borrow().files.steps().dies_in_all(output.dice.below(3) as usize);
                stage.desk.works("AtDrive(");
                stage.desk.there.0.borrow().files.steps().forget();
            }
            waits(&stage, false);
            begins_again(&mut stage);
            let kept = stage.desk.model()[Terminals].children.get(&stage.key(1)).unwrap().kept.offset;
            from_a_picture += usize::from(kept > 0);
            is_whole(&stage, &all, &format!("seed {seed}, with a picture up to {kept}"));
        }
    }
    assert!(from_a_picture >= 8, "{from_a_picture}");
}
/// The same with this machine's drive, and a core that the system kills: a program of its own, which is this test once more.
#[test]
#[ignore = "the same for long: 200 programs with real files, each killed at any moment"]
fn killed_by_the_system_at_any_moment() {
    const IS_THE_CORE: &str = "a-core";
    const SENT: &str = "sent";
    if let Ok(seed) = std::fs::read_to_string(IS_THE_CORE) {
        return is_a_core_until_it_is_killed(seed.parse().unwrap(), Path::new(SENT));
    }
    struct Core(std::process::Child);
    impl Drop for Core {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let (mut from_a_picture, mut dice) = (0, Dice(7));
    for seed in 0..200 {
        let root = std::env::temp_dir().join(format!("deckhand-screens-{}-{seed}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join(IS_THE_CORE), seed.to_string()).unwrap();
        let args = ["--exact", "terminal::adopt::tests::killed_by_the_system_at_any_moment", "--ignored"];
        let mut core = Core(std::process::Command::new(std::env::current_exe().unwrap()).args(args).current_dir(&root).stdout(std::process::Stdio::null()).spawn().unwrap());
        while !root.join(SENT).exists() {
            assert!(core.0.try_wait().unwrap().is_none(), "it never began");
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_micros(dice.below(150_000)));
        drop(core);
        let sent = std::fs::read(root.join(SENT)).unwrap().try_into().map_or(0, u64::from_le_bytes) as usize;

        // The holder has gone on, and here is the next core.
        let (mut output, mut all) = (Output::new(seed), vec![]);
        while all.len() < sent {
            all.extend(output.next());
        }
        assert_eq!(all.len(), sent);
        // (the core that begins this stage has no terminals yet, and so no files are left by it)
        let (screens, aside) = (root.join(&HOME[1..]).join("run/v2/screens"), root.join("aside"));
        let has_screens = std::fs::rename(&screens, &aside).is_ok();
        let mut stage = Stage::of(Desk::on_this_machine(&root));
        waits(&stage, true);
        let child = stage.key(1);
        stage.desk.restart(Ends::Killed);
        if has_screens {
            let _ = std::fs::remove_dir_all(&screens);
            std::fs::rename(&aside, &screens).unwrap();
        }
        {
            let holder = &mut stage.desk.there.0.borrow_mut().holder;
            holder.output_held = Some(HELD);
            holder.was_sent(child, &all);
            all.extend(output.next());
            holder.prints(child, &all[sent..]);
        }
        waits(&stage, false);
        stage.desk.attaches();
        stage.desk.holder(|holder| holder.reads_all());
        let kept = stage.desk.model()[Terminals].children.get(&child).unwrap().kept.offset;
        from_a_picture += usize::from(kept > 0);
        is_whole(&stage, &all, &format!("seed {seed}, sent {sent}, with a picture up to {kept}"));
        drop(stage);
        std::fs::remove_dir_all(&root).unwrap();
    }
    println!("{from_a_picture} of 200 with a picture");
    assert!(from_a_picture >= 100, "{from_a_picture}");
}
fn is_a_core_until_it_is_killed(seed: u64, sent: &Path) {
    let mut stage = Stage::of(Desk::on_this_machine(&std::env::current_dir().unwrap()));
    let (mut output, mut all) = (Output::new(seed), 0u64);
    // (it ends by itself, too)
    let began = std::time::Instant::now();
    while began.elapsed() < Duration::from_secs(20) {
        let piece = output.next();
        all += piece.len() as u64;
        // (what is written over in one go is there whole, whenever it is killed)
        std::fs::write(sent.with_extension("new"), all.to_le_bytes()).unwrap();
        std::fs::rename(sent.with_extension("new"), sent).unwrap();
        stage.prints(1, &piece);
        is_due(&mut stage, 1);
        stage.desk.later(Duration::from_secs(1));
    }
}
