//! Three clients in every order, one of them with two tabs, and two programs: at the end each tab shows what the core shows, the
//! programs got what was typed, once and in order, and nothing that was refused, and their questions were answered once. And
//! whoever types next sets the size, whatever was before.

use super::*;

/// The first number of each is whose: a page's, or a program's.
#[derive(Debug, Clone)]
enum Act {
    Prints(usize, usize),
    /// So many thousand lines.
    Floods(usize, usize),
    /// Its screen is made anew, as after a crash.
    Anew(usize),
    Attaches(usize),
    Detaches(usize),
    Types(usize),
    /// It moves the mouse, or scrolls.
    Points(usize),
    Focus(usize, bool),
    Fits(usize, u16, u16),
    /// So much of what it sent arrives.
    Arrives(usize, usize),
    /// Its client reads so many things. Until then it is slow.
    Reads(usize, usize),
    GivesBack(usize),
    Goes(usize),
    Comes(usize),
    /// Its user loads the page anew.
    Reloads(usize),
    /// A tab shows this one, or none.
    Shows(usize, Option<usize>),
    Turn,
    /// The holder reads all, and the program so much.
    ProgramReads(usize, usize),
    /// Deckhand types so much itself that there is room for only so many bytes more. Or the program has read all of that.
    Fills(usize, Option<usize>),
    /// The holder's link is lost, and so many frames on it still arrive.
    HolderGoes(usize),
    HolderComes,
}
/// The window, a browser and a machine at the first tab, and the window at the second.
const PAGES: usize = 4;
const TABS: [usize; PAGES] = [0, 0, 0, 1];
fn act() -> impl Strategy<Value = Act> {
    let (who, of) = (|| 0..PAGES, || 0..2usize);
    prop_oneof![
        12 => (of(), 0..PRINTED.len()).prop_map(|(of, which)| Act::Prints(of, which)),
        // (a few that are too much for a viewer, and they take most of the time)
        1 => (of(), prop_oneof![6 => 1..5usize, 1 => 55..70usize]).prop_map(|(of, lines)| Act::Floods(of, lines)),
        1 => of().prop_map(Act::Anew),
        2 => who().prop_map(Act::Attaches),
        1 => who().prop_map(Act::Detaches),
        6 => who().prop_map(Act::Types),
        1 => who().prop_map(Act::Points),
        3 => (who(), any::<bool>()).prop_map(|(who, has)| Act::Focus(who, has)),
        4 => (who(), 5..70u16, 2..20u16).prop_map(|(who, cols, rows)| Act::Fits(who, cols, rows)),
        14 => (who(), 1..9usize).prop_map(|(who, most)| Act::Arrives(who, most)),
        12 => (who(), prop_oneof![1..4usize, Just(1000)]).prop_map(|(who, most)| Act::Reads(who, most)),
        6 => who().prop_map(Act::GivesBack),
        3 => who().prop_map(Act::Goes),
        8 => who().prop_map(Act::Comes),
        1 => who().prop_map(Act::Reloads),
        1 => (of(), prop_oneof![1 => Just(None), 5 => of().prop_map(Some)]).prop_map(|(on, of)| Act::Shows(on, of)),
        8 => Just(Act::Turn),
        5 => (of(), 0..200usize).prop_map(|(of, most)| Act::ProgramReads(of, most)),
        3 => (of(), prop_oneof![2 => (0..12usize).prop_map(Some), 1 => Just(None)]).prop_map(|(of, room)| Act::Fills(of, room)),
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
const HAS_TO_HAPPEN: [&str; 12] = [
    "a picture in the place of what waited",
    "went on without a picture",
    "lost what was typed on its way",
    "lost input on its way to the holder",
    "the program heard of the keyboard",
    "a question was answered",
    "something was refused",
    "a link was lost before it was said that something was refused",
    "a screen was made anew before somebody",
    "a tab had another terminal",
    "typed on a link that was full",
    "a first picture beside a flood",
];
/// What Deckhand types itself.
const FILLS: u8 = b'~';

/// The first and the last are one client's, on one link.
fn of_client(who: usize) -> impl Iterator<Item = usize> {
    (0..PAGES).filter(move |other| who % (PAGES - 1) == other % (PAGES - 1))
}
/// It has a link again, for all of its pages.
fn comes(stage: &mut Stage, pages: &mut [Page; PAGES], who: usize) {
    if !pages[who].is_here {
        pages[who].comes_back(stage);
        let its = pages[who].who.clone();
        of_client(who).for_each(|other| (pages[other].who, pages[other].is_here) = (its.clone(), true));
    }
}

/// How much each program asked, of what reached the core: while nobody takes what one prints, the holder keeps it up to its limit and
/// lets go of the oldest, as in v1.
#[derive(Default)]
struct Asked {
    count: [usize; 2],
    /// Where each question stands in the output that the holder hasn't passed on.
    waits: [VecDeque<u64>; 2],
}
impl Asked {
    fn prints(&mut self, stage: &mut Stage, of: usize, bytes: &[u8]) {
        let n = of as u64 + 1;
        if bytes == QUESTION.as_bytes() {
            self.count[of] += 1;
            self.waits[of].push_back(stage.desk.there.0.borrow().holder.printed(stage.key(n)).len() as u64);
        }
        stage.prints(n, bytes);
    }
    /// After each step. (What is gone was never passed on: that is done first.)
    fn looks(&mut self, stage: &Stage) {
        for (n, (count, waits)) in (1..).zip(self.count.iter_mut().zip(&mut self.waits)) {
            let of = stage.desk.there.0.borrow_mut().holder.record(stage.key(n));
            while let Some(at) = waits.pop_front_if(|at| *at < of.output_base.max(of.told)) {
                *count -= usize::from(at < of.output_base);
            }
        }
    }
}

fn fills(stage: &mut Stage, of: usize, room: Option<usize>) {
    let child = stage.key(of as u64 + 1);
    stage.desk.happens(|cx| cx.model[Terminals].screens.get_mut(&child).unwrap().typing.fills(FILLS, room));
}

fn run(acts: &[Act], seen: &mut Seen) {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.shows(2, Some(2), false);
    let window = Page::window(&mut stage, 1);
    let second = Page::new(window.who.clone(), 2, &[PictureFormat::Vt, PictureFormat::Ghostty]);
    let mut pages = [window, Page::browser(&mut stage, 1), Page::machine(&mut stage, 1), second];
    // Each page's words, in their order.
    let mut typed: [Vec<String>; PAGES] = Default::default();
    // What each tab shows, and what was asked by each program.
    let (mut shown, mut asked, mut count) = ([Some(0), Some(1)], Asked::default(), 0);
    let is_linked = |stage: &Stage| stage.desk.there.0.borrow().holder.linked;
    let is_full = |stage: &Stage, page: &Page| stage.desk.there.0.borrow().links.get(&page.who.link).is_some_and(|link| !link.flows(0));
    let mut saw = |what, times: usize| *seen.entry(what).or_default() += times;
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    for act in acts.iter().cloned() {
        match act {
            Act::Prints(of, which) => asked.prints(&mut stage, of, PRINTED[which].as_bytes()),
            Act::Floods(of, thousands) => {
                let lines: String = (0..thousands * 1000).map(|n| format!("{n} {}\r\n", "flood ".repeat(12))).collect();
                asked.prints(&mut stage, of, lines.as_bytes());
            }
            Act::Anew(of) => {
                let n = of as u64 + 1;
                saw(HAS_TO_HAPPEN[8], pages.iter().zip(TABS).filter(|(page, on)| page.vt.is_some() && shown[*on] == Some(of)).count());
                stage.makes_anew(n);
                asked.prints(&mut stage, of, b"made anew\r\n");
            }
            Act::Attaches(who) if pages[who].is_here => pages[who].attaches(),
            Act::Detaches(who) if pages[who].is_here => pages[who].detaches(),
            // (nobody types in what they don't see yet: only with a picture can they say later which one it was)
            Act::Types(who) if pages[who].vt.is_some() => {
                count += 1;
                let word = format!("<{who}.{count}>");
                saw(HAS_TO_HAPPEN[10], usize::from(pages[who].channel.is_some() && is_full(&stage, &pages[who])));
                pages[who].types(word.as_bytes());
                typed[who].push(word);
            }
            Act::Points(who) if pages[who].vt.is_some() => pages[who].reports(b"\x1b[<65;3;4M"),
            Act::Focus(who, has) => pages[who].gets_keyboard(has),
            Act::Fits(who, cols, rows) => pages[who].has_room_for(cols, rows),
            Act::Arrives(who, most) if pages[who].is_here => pages[who].arrives(&mut stage, most),
            Act::Reads(who, most) if pages[who].is_here => {
                let link = pages[who].who.link;
                for _ in 0..most {
                    let before = pages.each_ref().map(|page| (page.pictures, page.went_on, page.vt.is_some(), page.run.clone(), page.is_refused.len()));
                    let was_full = is_full(&stage, &pages[who]);
                    if reads_one(&mut stage, link, &mut pages.each_mut()).is_none() {
                        break;
                    }
                    for (page, (pictures, went_on, had, run, refused)) in pages.iter().zip(before) {
                        saw(HAS_TO_HAPPEN[0], usize::from(had && page.pictures > pictures));
                        saw(HAS_TO_HAPPEN[11], usize::from(!had && page.pictures > pictures && was_full));
                        saw(HAS_TO_HAPPEN[1], page.went_on - went_on);
                        saw(HAS_TO_HAPPEN[9], usize::from(run.is_some() && page.run != run));
                        saw(HAS_TO_HAPPEN[6], usize::from(page.is_refused.len() > refused));
                    }
                }
            }
            Act::GivesBack(who) => pages[who].gives_back(),
            Act::Goes(who) => {
                for who in of_client(who) {
                    saw(HAS_TO_HAPPEN[2], usize::from(pages[who].up.iter().any(|up| matches!(up, Up::OnChannel(_, OnChannel::Typed { .. })))));
                    let terminals = &stage.desk.model()[Terminals];
                    let told = terminals.viewers.iter().filter_map(|(_, it)| it.of.as_ref()).find(|told| Some(&told.run) == pages[who].run.as_ref());
                    saw(HAS_TO_HAPPEN[7], usize::from(told.is_some_and(|told| terminals.screens[&told.child].typing.stands_for(&told.run).1 > pages[who].refused)));
                    pages[who].loses_its_link(&mut stage);
                }
            }
            Act::Comes(who) if !pages[who].is_here => {
                comes(&mut stage, &mut pages, who);
                of_client(who).for_each(|who| pages[who].attaches());
            }
            Act::Reloads(who) => {
                for who in of_client(who) {
                    pages[who].loses_its_link(&mut stage);
                    pages[who].forgets();
                }
            }
            Act::Shows(on, of) => {
                shown[on] = of;
                let child = of.map(|of| stage.key(of as u64 + 1));
                stage.desk.does(|cx| terminal::shows(cx, tab(on as u64 + 1), child, false));
            }
            Act::Turn => stage.goes_on(),
            Act::ProgramReads(of, most) if is_linked(&stage) => stage.reads_input(of as u64 + 1, most),
            Act::Fills(of, room) => fills(&mut stage, of, room),
            Act::HolderGoes(arrive) if is_linked(&stage) => {
                saw(HAS_TO_HAPPEN[3], usize::from(stage.desk.there.0.borrow().holder.unread() > arrive));
                stage.desk.cuts(arrive);
            }
            Act::HolderComes if !is_linked(&stage) => stage.desk.attaches(),
            _ => {}
        }
        asked.looks(&stage);
    }

    // Everybody comes back, looks, and reads all.
    if !is_linked(&stage) {
        stage.desk.attaches();
    }
    for (on, shown) in shown.iter_mut().enumerate().filter(|(_, shown)| shown.is_none()) {
        *shown = Some(on);
        stage.shows(on as u64 + 1, Some(on as u64 + 1), false);
    }
    let stands = |stage: &Stage| [1, 2].map(|n| stage.desk.there.0.borrow_mut().holder.record(stage.key(n)).input);
    let all_read = |stage: &mut Stage, pages: &mut [Page; PAGES]| {
        settle(stage, &mut pages.each_mut());
        loop {
            let before = stands(stage);
            (1..=2).for_each(|n| stage.reads_input(n, usize::MAX));
            settle(stage, &mut pages.each_mut());
            if before == stands(stage) {
                return;
            }
        }
    };
    settle(&mut stage, &mut pages.each_mut());
    (0..2).for_each(|of| fills(&mut stage, of, None));
    for who in 0..PAGES {
        comes(&mut stage, &mut pages, who);
        if !pages[who].wants {
            pages[who].attaches();
        }
    }
    all_read(&mut stage, &mut pages);
    asked.looks(&stage);
    assert!(asked.waits.iter().all(VecDeque::is_empty), "the holder has passed on all that it kept");

    let of = |who: usize| shown[TABS[who]].expect("each shows one") as u64 + 1;
    for (who, page) in pages.iter().enumerate() {
        assert_same(&stage.screen(of(who)).vt, page, &format!("page {who}"));
        assert_eq!(page.taken, page.typed.len(), "page {who} knows of all that it typed what became of it");
    }
    let got = [1, 2].map(|n| {
        let mut all = stage.got(n);
        all.retain(|byte| *byte != FILLS);
        String::from_utf8(all).unwrap()
    });
    for (page, words) in pages.iter().zip(&typed) {
        let [refused, unknown] = [&page.is_refused, &page.unknown].map(|bytes| String::from_utf8_lossy(bytes).into_owned());
        let mut from = [0; 2];
        for word in words {
            let at: Vec<(usize, usize)> = got.iter().enumerate().flat_map(|(n, got)| got.match_indices(&**word).map(move |(at, _)| (n, at))).collect();
            let expected = if refused.contains(&**word) {
                0..=0
            } else if unknown.contains(&**word) {
                0..=1
            } else {
                1..=1
            };
            assert!(expected.contains(&at.len()), "{word} arrived {} times, and should {expected:?}", at.len());
            if let [(n, at)] = at[..] {
                assert!(at >= from[n], "{word} came too early");
                from[n] = at;
            }
        }
    }
    for (n, (got, asked)) in got.iter().zip(asked.count).enumerate() {
        // (unless there is no room for it, as word of the keyboard has none: the program doesn't read. An answer has six bytes or more)
        let (answers, unanswered) = (got.matches('R').count(), stage.screen(n as u64 + 1).unanswered / 6);
        assert!(answers <= asked && asked <= answers + unanswered, "each question has one answer, whoever looks: {answers} of {asked}");
        saw(HAS_TO_HAPPEN[4], got.matches("\x1b[I").count() + got.matches("\x1b[O").count());
        saw(HAS_TO_HAPPEN[5], asked);
    }

    for who in 0..PAGES {
        pages[who].types(b"!");
        settle(&mut stage, &mut pages.each_mut());
        stage.desk.holder(|holder| holder.reads_all());
        let has = stage.screen(of(who)).vt.size();
        assert_eq!(pages[who].fits.map_or(has, size::of), has, "page {who} typed last");
        assert_eq!(stage.sizes(of(who)).last().copied().unwrap_or(SIZE), has, "the program is told");
        for (other, page) in pages.iter().enumerate() {
            assert_same(&stage.screen(of(other)).vt, page, &format!("page {other}, when {who} has typed"));
        }
    }
}

fn cases(count: u32) -> ProptestConfig {
    ProptestConfig { failure_persistence: None, max_shrink_iters: 2000, ..ProptestConfig::with_cases(count) }
}
/// After `enough` of them it goes on only as long as something hasn't happened yet.
fn runs(mut runner: TestRunner, enough: usize) -> Seen {
    let count = std::cell::Cell::new(0);
    let seen = std::cell::RefCell::new(Seen::new());
    runner
        .run(&prop::collection::vec(act(), 1..120), |acts| {
            count.set(count.get() + 1);
            if count.get() <= enough || !HAS_TO_HAPPEN.iter().all(|what| seen.borrow().get(what).is_some_and(|times| *times > 0)) {
                run(&acts, &mut seen.borrow_mut());
            }
            Ok(())
        })
        .unwrap_or_else(|why| panic!("{why}"));
    seen.into_inner()
}
/// Always the same ones, so that it doesn't depend on luck what they reach. (With this seed they reach all of it soon.)
#[test]
fn whoever_looks_sees_the_same_and_what_they_type_arrives_once() {
    let mut seen = runs(TestRunner::new_with_rng(cases(100), TestRng::from_seed(RngAlgorithm::ChaCha, &[5; 32])), 10);
    // (the long one found these: a question that the holder lets go of before a core is there again, or before that has said from where
    // on it wants the output, and two that come at once when there is no room for an answer)
    let asks = |of| Act::Prints(of, PRINTED.iter().position(|it| *it == QUESTION).unwrap());
    run(&[Act::HolderGoes(0), asks(0), Act::Floods(0, 20)], &mut seen);
    run(&[Act::HolderGoes(0), asks(1), Act::HolderComes, Act::Floods(1, 20)], &mut seen);
    run(&[Act::HolderGoes(0), asks(1), asks(1), Act::Fills(1, Some(0)), Act::HolderComes], &mut seen);
    for what in HAS_TO_HAPPEN {
        assert!(seen.get(what).is_some_and(|times| *times > 0), "never: {what}. {seen:?}");
    }
}
#[test]
#[ignore = "the same for long: other ones each time, a minute"]
fn whoever_looks_sees_the_same_for_long() {
    const CASES: u32 = 20;
    let began = std::time::Instant::now();
    let (mut count, mut seen) = (0, Seen::new());
    loop {
        runs(TestRunner::new(cases(CASES)), usize::MAX).into_iter().for_each(|(what, times)| *seen.entry(what).or_default() += times);
        count += CASES;
        if began.elapsed().as_secs() >= 55 {
            break;
        }
    }
    println!("{count} of them: {seen:?}");
}
