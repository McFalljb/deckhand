//! Three viewers in every order: at the end each shows what the core shows, the program got what was typed, once and in
//! order, and its questions were answered once. And whoever types next sets its size, whatever was before.

use super::*;

#[derive(Debug, Clone)]
enum Act {
    Prints(usize),
    /// So many thousand lines.
    Floods(usize),
    Attaches(usize),
    Detaches(usize),
    Types(usize),
    /// It moves the mouse, or scrolls.
    Points(usize),
    Focus(usize, bool),
    Fits(usize, u16, u16),
    /// So much of what it sent arrives.
    Arrives(usize, usize),
    /// It reads so many things. Until then it is slow.
    Reads(usize, usize),
    GivesBack(usize),
    Goes(usize),
    Comes(usize),
    /// Its user loads the page anew.
    Reloads(usize),
    Turn,
    /// The holder reads all, and the program so much.
    ProgramReads(usize),
    /// The holder's link is lost, and so many frames on it still arrive.
    HolderGoes(usize),
    HolderComes,
}
const COUNT: usize = 3;
fn act() -> impl Strategy<Value = Act> {
    let who = || 0..COUNT;
    prop_oneof![
        10 => (0..PRINTED.len()).prop_map(Act::Prints),
        // (a few that are too much for a viewer, and they take most of the time)
        1 => prop_oneof![6 => 1..5usize, 1 => 55..70usize].prop_map(Act::Floods),
        2 => who().prop_map(Act::Attaches),
        1 => who().prop_map(Act::Detaches),
        5 => who().prop_map(Act::Types),
        1 => who().prop_map(Act::Points),
        3 => (who(), any::<bool>()).prop_map(|(who, has)| Act::Focus(who, has)),
        4 => (who(), 5..70u16, 2..20u16).prop_map(|(who, cols, rows)| Act::Fits(who, cols, rows)),
        12 => (who(), 1..9usize).prop_map(|(who, most)| Act::Arrives(who, most)),
        12 => (who(), prop_oneof![1..4usize, Just(1000)]).prop_map(|(who, most)| Act::Reads(who, most)),
        6 => who().prop_map(Act::GivesBack),
        3 => who().prop_map(Act::Goes),
        8 => who().prop_map(Act::Comes),
        1 => who().prop_map(Act::Reloads),
        8 => Just(Act::Turn),
        5 => (0..200usize).prop_map(Act::ProgramReads),
        2 => (0..4usize).prop_map(Act::HolderGoes),
        2 => Just(Act::HolderComes),
    ]
}
/// Whole sequences and halves of them. (Not what a picture in text can't say: `picture`. So no letter has the byte 0x96, which
/// protects cells if it comes after half a sequence.)
const PRINTED: &[&str] = &[
    "a line\r\n",
    "\x1b[1;31mred\x1b[0m and \x1b[48;2;1;2;3mdark\x1b[0m\r\n",
    "a line that is longer than any of these screens is wide, so that it goes on in the next row, and in the one after it\r\n",
    "\x1b[3;4H",
    "\x1b[2J\x1b[H",
    "\x1b[K",
    "\x1b[3",
    "2mhalf a sequence before it\x1b[m",
    "\u{1f469}\u{200d}\u{1f467} e\u{301} \u{65e5}\u{672c}\r\n",
    "\u{65e5}\u{672c}\x1b[2D",
    "\x1b[?1049h\x1b[2J\x1b[Ha program with a screen of its own",
    "\x1b[?1049l",
    "\x1b[?1004h",
    "\x1b[?1004l",
    "\x1b[?25l\x1b[4 q",
    "\x1b[?25h\x1b[0 q",
    "\x1b]2;a title\x07",
    "\x1b]4;1;rgb:12/34/56\x07\x1b]11;#102030\x07",
    "\x1b]104\x07\x1b]111\x07",
    QUESTION,
    "\x1b[2;5r\x1b[5;1H\n\n",
    "\x1b[r",
    "\x1b[?2004h",
    "\x1b[2L\x1b[3P\x1b[2@",
    "\t\ttabs\r\n",
];
const QUESTION: &str = "\x1b[6n";

/// How often something happened that a run of all of these has to have seen.
type Seen = BTreeMap<&'static str, usize>;
const HAS_TO_HAPPEN: [&str; 6] = [
    "a picture in the place of what waited",
    "went on without a picture",
    "lost what was typed on its way",
    "lost input on its way to the holder",
    "the program heard of the keyboard",
    "a question was answered",
];

/// What one of them typed. A word surely arrives, but not if the page was loaded anew before it was told that the core has it.
type Words = Vec<(String, bool)>;

fn run(acts: &[Act], seen: &mut Seen) {
    let mut stage = Stage::new();
    let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB), Page::machine(&mut stage, TAB)];
    let mut typed: [Words; COUNT] = Default::default();
    let (mut asked, mut count) = (0, 0);
    let is_linked = |stage: &Stage| stage.desk.there.0.borrow().holder.linked;
    let mut saw = |what, times: usize| *seen.entry(what).or_default() += times;
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    for act in acts.iter().cloned() {
        match act {
            Act::Prints(which) => {
                asked += usize::from(PRINTED[which] == QUESTION);
                stage.prints(1, PRINTED[which].as_bytes());
            }
            Act::Floods(thousands) => {
                let lines: String = (0..thousands * 1000).map(|n| format!("{n} {}\r\n", "flood ".repeat(12))).collect();
                stage.prints(1, lines.as_bytes());
            }
            Act::Attaches(who) if pages[who].is_here => pages[who].attaches(),
            Act::Detaches(who) if pages[who].is_here => pages[who].detaches(),
            // (nobody types in what they don't see yet: only with a picture can they say later which one it was)
            Act::Types(who) if pages[who].vt.is_some() => {
                count += 1;
                let word = format!("<{who}.{count}>");
                pages[who].types(word.as_bytes());
                typed[who].push((word, true));
            }
            Act::Points(who) if pages[who].vt.is_some() => pages[who].types(b"\x1b[<65;3;4M"),
            Act::Focus(who, has) => pages[who].gets_keyboard(has),
            Act::Fits(who, cols, rows) => pages[who].has_room_for(cols, rows),
            Act::Arrives(who, most) if pages[who].is_here => pages[who].arrives(&mut stage, most),
            Act::Reads(who, most) if pages[who].is_here => {
                for _ in 0..most {
                    let (pictures, went_on, had) = (pages[who].pictures, pages[who].went_on, pages[who].vt.is_some());
                    if !pages[who].reads_one(&mut stage) {
                        break;
                    }
                    saw(HAS_TO_HAPPEN[0], usize::from(had && pages[who].pictures > pictures));
                    saw(HAS_TO_HAPPEN[1], pages[who].went_on - went_on);
                }
            }
            Act::GivesBack(who) => pages[who].gives_back(),
            Act::Goes(who) => {
                saw(HAS_TO_HAPPEN[2], usize::from(pages[who].up.iter().any(|up| matches!(up, Up::OnChannel(_, OnChannel::Typed { .. })))));
                pages[who].loses_its_link(&mut stage);
            }
            Act::Comes(who) if !pages[who].is_here => {
                pages[who].comes_back(&mut stage);
                pages[who].attaches();
            }
            Act::Reloads(who) => {
                pages[who].loses_its_link(&mut stage);
                let [all, taken] = [&pages[who].typed[..], &pages[who].typed[..pages[who].taken]].map(|bytes| String::from_utf8_lossy(bytes).into_owned());
                for (word, is_sure) in &mut typed[who] {
                    *is_sure &= !all.contains(&**word) || taken.contains(&**word);
                }
                pages[who].forgets();
            }
            Act::Turn => stage.goes_on(),
            Act::ProgramReads(most) if is_linked(&stage) => stage.reads_input(1, most),
            Act::HolderGoes(arrive) if is_linked(&stage) => {
                saw(HAS_TO_HAPPEN[3], usize::from(stage.desk.there.0.borrow().holder.unread() > arrive));
                stage.desk.cuts(arrive);
            }
            Act::HolderComes if !is_linked(&stage) => stage.desk.attaches(),
            _ => {}
        }
    }

    // Everybody comes back, looks, and reads all.
    if !is_linked(&stage) {
        stage.desk.attaches();
    }
    for page in &mut pages {
        page.comes_back(&mut stage);
        if !page.wants {
            page.attaches();
        }
    }
    settle(&mut stage, &mut pages.each_mut());
    stage.reads_input(1, usize::MAX);
    settle(&mut stage, &mut pages.each_mut());
    stage.reads_input(1, usize::MAX);

    for (who, page) in pages.iter().enumerate() {
        assert_same(&stage.screen(1).vt, page, &format!("viewer {who}"));
        assert_eq!(page.taken, page.typed.len(), "all that viewer {who} typed was taken");
    }
    let got = String::from_utf8(stage.got(1)).unwrap();
    for words in &typed {
        let mut from = 0;
        for (word, is_sure) in words {
            let at: Vec<usize> = got.match_indices(&**word).map(|(at, _)| at).collect();
            assert!(at.len() == 1 || at.is_empty() && !is_sure, "{word} was typed once, and the program got it {} times", at.len());
            if let [at] = at[..] {
                assert!(at >= from, "{word} came too early");
                from = at;
            }
        }
    }
    assert_eq!(got.matches('R').count(), asked, "each question has one answer, whoever looks");
    saw(HAS_TO_HAPPEN[4], got.matches("\x1b[I").count() + got.matches("\x1b[O").count());
    saw(HAS_TO_HAPPEN[5], asked);

    for who in 0..COUNT {
        pages[who].types(b"!");
        settle(&mut stage, &mut pages.each_mut());
        stage.desk.holder(|holder| holder.reads_all());
        let has = stage.screen(1).vt.size();
        assert_eq!(pages[who].fits.map_or(has, size::of), has, "viewer {who} typed last");
        assert_eq!(stage.sizes(1).last().copied().unwrap_or(SIZE), has, "the program is told");
        for (other, page) in pages.iter().enumerate() {
            assert_same(&stage.screen(1).vt, page, &format!("viewer {other}, when {who} has typed"));
        }
    }
}

fn cases(count: u32) -> ProptestConfig {
    ProptestConfig { failure_persistence: None, max_shrink_iters: 2000, ..ProptestConfig::with_cases(count) }
}
fn runs(mut runner: TestRunner) -> Seen {
    let seen = std::cell::RefCell::new(Seen::new());
    runner
        .run(&prop::collection::vec(act(), 1..120), |acts| {
            run(&acts, &mut seen.borrow_mut());
            Ok(())
        })
        .unwrap_or_else(|why| panic!("{why}"));
    seen.into_inner()
}
/// Always the same ones, so that it doesn't depend on luck what they reach.
#[test]
fn whoever_looks_sees_the_same_and_what_they_type_arrives_once() {
    let seen = runs(TestRunner::new_with_rng(cases(150), TestRng::deterministic_rng(RngAlgorithm::ChaCha)));
    for what in HAS_TO_HAPPEN {
        assert!(seen.get(what).is_some_and(|times| *times > 0), "never: {what}. {seen:?}");
    }
}
#[test]
#[ignore = "other ones each time, for eight minutes: in a release build"]
fn whoever_looks_sees_the_same_for_long() {
    const CASES: u32 = 100;
    let began = std::time::Instant::now();
    let (mut count, mut seen) = (0, Seen::new());
    while began.elapsed().as_secs() < 8 * 60 {
        runs(TestRunner::new(cases(CASES))).into_iter().for_each(|(what, times)| *seen.entry(what).or_default() += times);
        count += CASES;
    }
    println!("{count} of them: {seen:?}");
}
