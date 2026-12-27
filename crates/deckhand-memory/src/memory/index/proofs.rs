//! However the files change and whenever the core is killed: in the end the index has what one has that was built just now. And it is
//! built when somebody has a reason, one small step at a time.

use std::{collections::BTreeMap, path::Path, time::Duration};

use deckhand_files::sqlite::{
    memory::{ChatRef, Filter, Index, Listing, Owner, Sees, SignIn as Account, Those},
    query::QueryLimits,
};
use deckhand_protocol::{caller::Caller, command::library::MemorySetRetention, text::HarnessId, view::ViewName};
use proptest::prelude::*;
use serde_json::{Value, json};

use super::{look::ENTRIES, *};
use crate::{
    engine::{
        io::files::Last,
        testing::{Desk, Ends, Heard, disk::Disk},
    },
    memory,
    workspace::{
        Held, OpenIn,
        testing::{looks as looks_at_folders, projects, repository},
    },
};

/// (In two parts: nobody is to find one here.)
const SECRET: &str = concat!("gh", "p_0123456789abcdefghijABCDEFGHIJ012345");
const LIMITS: QueryLimits = QueryLimits { sql_bytes: 4096, value_bytes: 8192, columns: 32, depth: 24, selects: 4, steps: 50_000_000, rows: 100_000, bytes: 1 << 26, memory: 256 << 20 };

fn at(path: &str) -> Place {
    Place::new(path).unwrap()
}
/// `/a` is an account of Claude Code's, and so on. Pi has one alone.
fn sign_in(harness: Harness, account: &str) -> SignIn {
    SignIn { harness: HarnessId::new(harness.name()).unwrap(), folder: Some(account).filter(|it| !it.is_empty()).map(at) }
}
fn chats_in(harness: Harness, account: &str) -> (SignIn, Place) {
    (sign_in(harness, account), at(&format!("{account}/{}", harness.chats_in())))
}
fn sees(harness: Harness, account: &str) -> Sees {
    let folder = Some(account.to_owned()).filter(|it| !it.is_empty());
    Sees { sign_ins: Those::These(vec![Account { harness, folder }]), ..Sees::everything() }
}
fn project(path: &str) -> Option<Owner> {
    Some(Owner::Project(path.into()))
}

fn claude_in(folder: &str, by_user: bool, text: &str) -> Value {
    let role = if by_user { "user" } else { "assistant" };
    json!({"type": role, "cwd": folder, "timestamp": "2026-12-01T10:00:00Z", "message": {"role": role, "content": text}})
}
fn claude(text: &str) -> Value {
    claude_in("/w/site", true, text)
}
fn pi(id: &str, folder: &str, texts: &[&str]) -> Vec<Value> {
    let said = |text: &&str| json!({"type": "message", "timestamp": "2026-12-01T10:00:00Z", "message": {"role": "user", "content": text}});
    [json!({"type": "session", "id": id, "cwd": folder, "timestamp": "2026-12-01T09:00:00Z"})].into_iter().chain(texts.iter().map(said)).collect()
}
fn lines(all: &[Value]) -> String {
    all.iter().map(|line| format!("{line}\n")).collect()
}
/// As zstd writes what it can't make smaller: a window of 2 MiB, and blocks with their length and whether each is the last.
fn packed(text: &[u8]) -> Vec<u8> {
    let parts: Vec<&[u8]> = if text.is_empty() { vec![text] } else { text.chunks(1 << 17).collect() };
    let block = |(n, part): (usize, &&[u8])| [&(part.len() << 3 | usize::from(n + 1 == parts.len())).to_le_bytes()[..3], part].concat();
    let blocks = parts.iter().enumerate().flat_map(block);
    [0x28, 0xb5, 0x2f, 0xfd, 0, 11 << 3].into_iter().chain(blocks).collect()
}

// ---- the world

fn disk(desk: &Desk) -> Disk {
    desk.there.0.borrow().files.clone()
}
fn knows(desk: &mut Desk, folders: &[(SignIn, Place)]) {
    let folders = folders.to_vec();
    desk.does(|cx| chats_are_in(cx, folders));
}
fn knows_all(desk: &mut Desk) {
    use Harness::{Claude, Codex, Pi};
    knows(desk, &[chats_in(Claude, "/a"), chats_in(Claude, "/b"), chats_in(Codex, "/x"), (sign_in(Pi, ""), at("/pi/sessions"))]);
}
/// So many steps, or until it rests.
fn steps(desk: &mut Desk, most: usize) -> usize {
    (0..most).take_while(|_| desk.is_at_work("Build") && (desk.works("Build"), true).1).count()
}
fn builds(desk: &mut Desk) -> usize {
    let taken = steps(desk, 100_000);
    look(desk, |index| index.check().unwrap());
    taken
}
/// Somebody says that there is more, and all of it is read.
fn builds_more(desk: &mut Desk) -> usize {
    builds(desk);
    desk.does(has_more);
    desk.later(APART);
    builds(desk)
}
fn look<T>(desk: &Desk, what: impl FnOnce(&Index) -> T) -> T {
    what(desk.there.0.borrow().index.as_ref().expect("a step has had it"))
}
fn listed(index: &Index, sees: &Sees) -> Vec<Listing> {
    index.chats(sees, &Filter::default(), 0, 1000).unwrap()
}
fn names(desk: &Desk, sees: &Sees) -> Vec<String> {
    let mut names = look(desk, |index| listed(index, sees).into_iter().map(|it| it.conversation).collect::<Vec<_>>());
    names.sort();
    names
}
fn finds(desk: &Desk, sees: &Sees, word: &str) -> Vec<(String, u32)> {
    let hits = look(desk, |index| index.search(sees, &[word], &Filter::default(), 0, 100).unwrap());
    let mut found: Vec<_> = hits.into_iter().map(|hit| (hit.chat.unwrap().conversation, hit.turn)).collect();
    found.sort();
    found
}
fn only(desk: &Desk) -> Listing {
    let mut all = look(desk, |index| listed(index, &Sees::everything()));
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0)
}
/// All that is in an index, by account.
fn all_in(desk: &Desk) -> Vec<(Vec<Listing>, String)> {
    look(desk, |index| {
        let accounts = [(Harness::Claude, "/a"), (Harness::Claude, "/b"), (Harness::Codex, "/x"), (Harness::Pi, "")];
        accounts.map(|(harness, account)| {
            let sees = sees(harness, account);
            let mut chats = listed(index, &sees);
            chats.sort_by(|a, b| a.conversation.cmp(&b.conversation));
            let events = index.snapshot(&sees, None, 1000, LIMITS).unwrap().0.query("SELECT * FROM events ORDER BY 1, 3, 6", || false).unwrap();
            (chats, format!("{:?}", events.rows))
        })
    })
    .into()
}
/// The same, of one that is built now, with nothing known from before.
fn all_anew(desk: &Desk) -> Vec<(Vec<Listing>, String)> {
    let mut anew = Desk::new();
    anew.there.0.borrow_mut().files = disk(desk);
    knows_all(&mut anew);
    builds(&mut anew);
    all_in(&anew)
}

// ---- in the end it is all there, once

/// Somebody does something to one of the files, or to the core.
#[derive(Clone, Debug)]
enum Does {
    /// Adds to it, with so many long lines that nobody finds anything in.
    Grows {
        file: usize,
        words: Vec<usize>,
        long: usize,
    },
    /// Has begun to write a line, or has written all of it but its end.
    Half {
        file: usize,
        whole: bool,
    },
    /// Another text under this name. `anew`: in another file, as most programs save.
    Replaced {
        file: usize,
        words: Vec<usize>,
        long: usize,
        anew: bool,
    },
    Cut {
        file: usize,
        lines: usize,
    },
    /// One word for another, as long as it was: nobody sees that by its size.
    ChangedWithin {
        file: usize,
        line: usize,
    },
    Gone(usize),
    /// The same text there, too, and somebody has gone on with it.
    Copied {
        from: usize,
        to: usize,
        words: Vec<usize>,
    },
    Moved {
        from: usize,
        to: usize,
    },
    Steps(usize),
    /// Somebody writes it anew before each of so many steps.
    Pestered {
        file: usize,
        steps: usize,
        anew: bool,
    },
    /// All chats are too old, or none is.
    Expires(bool),
    Looks,
    /// The core is killed, and the next one begins.
    Killed,
    Rebuilt {
        anew: bool,
    },
}
/// (how a round is begun by whoever needs one)
fn looks(cx: &mut Cx<'_>, anew: bool) {
    drop(MemoryRebuild { from_scratch: Some(anew) }.run(cx).unwrap());
}
/// Two chats of Claude Code's, each in two folders of two accounts; one of Codex's, plain and packed; one of Pi's under two names.
const FILES: [&str; 12] = [
    "/a/projects/one/c1.jsonl",
    "/a/projects/two/c1.jsonl",
    "/b/projects/one/c1.jsonl",
    "/b/projects/two/c1.jsonl",
    "/a/projects/one/c2.jsonl",
    "/a/projects/two/c2.jsonl",
    "/b/projects/one/c2.jsonl",
    "/b/projects/two/c2.jsonl",
    "/x/sessions/2026/12/01/rollout-2026-12-01T10-00-00-x1.jsonl",
    "/x/sessions/2026/12/01/rollout-2026-12-01T10-00-00-x1.jsonl.zst",
    "/pi/sessions/--w--/2026-12-01T10_p1.jsonl",
    "/pi/sessions/--w--/2026-12-01T10_copy.jsonl",
];
const WORDS: [&str; 4] = ["alpha", "gamma", "delta", "omega"];
fn does() -> impl Strategy<Value = Does> {
    let file = || 0..FILES.len();
    let words = || prop::collection::vec(0..WORDS.len(), 1..4);
    let long = || prop_oneof![4 => Just(0usize), 1 => 1..8usize];
    prop_oneof![
        5 => (file(), words(), long()).prop_map(|(file, words, long)| Does::Grows { file, words, long }),
        2 => (file(), any::<bool>()).prop_map(|(file, whole)| Does::Half { file, whole }),
        2 => (file(), words(), long(), any::<bool>()).prop_map(|(file, words, long, anew)| Does::Replaced { file, words, long, anew }),
        1 => (file(), 0..4usize).prop_map(|(file, lines)| Does::Cut { file, lines }),
        1 => (file(), 0..6usize).prop_map(|(file, line)| Does::ChangedWithin { file, line }),
        1 => file().prop_map(Does::Gone),
        2 => (file(), file(), prop::collection::vec(0..WORDS.len(), 0..3)).prop_map(|(from, to, words)| Does::Copied { from, to, words }),
        1 => (file(), file()).prop_map(|(from, to)| Does::Moved { from, to }),
        6 => (1..12usize).prop_map(Does::Steps),
        1 => (file(), 1..20usize, any::<bool>()).prop_map(|(file, steps, anew)| Does::Pestered { file, steps, anew }),
        1 => any::<bool>().prop_map(Does::Expires),
        2 => Just(Does::Looks),
        1 => Just(Does::Killed),
        1 => any::<bool>().prop_map(|anew| Does::Rebuilt { anew }),
    ]
}
/// What the files say, as whoever wrote them knows it: whole lines, and what is behind the last.
#[derive(Default)]
struct Written(BTreeMap<usize, String>);
/// The chats in [`FILES`]: whose each is, and in which files.
const CHATS: [(&str, Harness, &str, std::ops::Range<usize>); 6] = [
    ("/a", Harness::Claude, "c1", 0..2),
    ("/b", Harness::Claude, "c1", 2..4),
    ("/a", Harness::Claude, "c2", 4..6),
    ("/b", Harness::Claude, "c2", 6..8),
    ("/x", Harness::Codex, "x1", 8..10),
    ("", Harness::Pi, "p1", 10..12),
];
impl Written {
    /// Of the same harness, so that a text is one of its.
    fn alike(a: usize, b: usize) -> bool {
        FILES[a][..2] == FILES[b][..2] || a < 8 && b < 8
    }
    fn more(file: usize, words: &[usize], long: usize, begins: bool) -> String {
        let long = std::iter::repeat_n(json!({"type": "nothing", "data": "x".repeat(50_000)}), long);
        let said = words.iter().map(|word| WORDS[*word]).map(|word| match file {
            ..8 => claude(word),
            8 | 9 => json!({"type": "response_item", "timestamp": "2026-12-01T10:00:00Z", "payload": {"type": "message", "role": "user", "content": word}}),
            _ => pi("", "", &[word]).remove(1),
        });
        let first = match file {
            _ if !begins => None,
            ..8 => None,
            8 | 9 => Some(json!({"type": "session_meta", "payload": {"id": "x1", "cwd": "/w/site", "source": "cli"}})),
            _ => Some(pi("p1", "/w/site", &[]).remove(0)),
        };
        lines(&first.into_iter().chain(long).chain(said).collect::<Vec<_>>())
    }
    /// `None`: nothing is to be done.
    fn does(&mut self, does: &Does) -> Option<(usize, bool)> {
        let Self(all) = self;
        Some(match does {
            Does::Grows { file, words, long } => {
                let text = all.entry(*file).or_default();
                let half = text.rfind('\n').map_or(0, |at| at + 1);
                if half < text.len() {
                    // (it goes on with that line, unless somebody has changed it)
                    let line = Self::more(*file, &[3], 0, false);
                    let rest = line.strip_prefix(&text[half..]).unwrap_or("\n").to_owned();
                    text.push_str(&rest);
                }
                text.push_str(&Self::more(*file, words, *long, text.is_empty()));
                (*file, false)
            }
            Does::Half { file, whole } => {
                let text = all.get_mut(file).filter(|text| text.ends_with('\n'))?;
                let line = Self::more(*file, &[3], 0, false);
                text.push_str(&line[..if *whole { line.len() - 1 } else { line.len() * 2 / 3 }]);
                (*file, false)
            }
            Does::Replaced { file, words, long, anew } => {
                all.insert(*file, Self::more(*file, words, *long, true));
                (*file, *anew)
            }
            Does::Cut { file, lines } => {
                let text = all.get_mut(file)?;
                *text = text.split_inclusive('\n').take(*lines).collect();
                (*file, false)
            }
            Does::ChangedWithin { file, line } => {
                let text = all.get_mut(file)?;
                *text = text.split_inclusive('\n').enumerate().map(|(n, it)| if n == *line { WORDS.iter().fold(it.to_owned(), |it, word| it.replace(word, "kappa")) } else { it.into() }).collect();
                (*file, false)
            }
            Does::Copied { from, to, words } if Self::alike(*from, *to) => {
                // (after the end of a line)
                let more = all.get(from).filter(|text| text.ends_with('\n')).map_or(String::new(), |_| Self::more(*to, words, 0, false));
                all.insert(*to, all.get(from)?.clone() + &more);
                (*to, true)
            }
            _ => return None,
        })
    }
}
fn happens(desk: &mut Desk, written: &mut Written, does: &Does) {
    let disk = disk(desk);
    if let Some((file, anew)) = written.does(does) {
        let text = written.0[&file].clone().into_bytes();
        let text = if FILES[file].ends_with(".zst") { packed(&text) } else { text };
        if anew {
            disk.put_anew(FILES[file], text)
        } else {
            disk.put(FILES[file], text)
        }
        return;
    }
    match does {
        Does::Gone(file) if written.0.remove(file).is_some() => disk.delete(FILES[*file]),
        // (a packed one is another text under a plain name)
        Does::Moved { from, to } if from != to && Written::alike(*from, *to) && *from != 9 && *to != 9 => {
            if let Some(text) = written.0.remove(from) {
                disk.rename(FILES[*from], FILES[*to]);
                written.0.insert(*to, text);
            }
        }
        Does::Steps(most) => drop(steps(desk, *most)),
        Does::Pestered { file, steps: most, anew } => (0..*most).for_each(|n| {
            happens(desk, written, &Does::Replaced { file: *file, words: vec![n % WORDS.len(); 9], long: 4, anew: *anew });
            steps(desk, 1);
            // (each file has far less than this: so it is of a few that went, and not of every time that it was written)
            let to_go = look(desk, |index| index.to_go().unwrap());
            assert!(to_go <= TO_GO + 300, "{to_go} pieces are to go");
        }),
        Does::Expires(all) => keeps_for(desk, if *all { 365 } else { 0 }),
        Does::Looks => {
            desk.does(has_more);
            desk.later(APART);
        }
        Does::Killed => {
            desk.restart(Ends::Killed);
            knows_all(desk);
        }
        Does::Rebuilt { anew } => desk.does(|cx| looks(cx, *anew)),
        _ => {}
    }
}
fn a_world() -> Desk {
    let mut desk = Desk::new();
    let disk = disk(&desk);
    ["/w/site", "/a/projects/one", "/a/projects/two", "/b/projects/one", "/b/projects/two", "/x/sessions/2026/12/01", "/pi/sessions/--w--"].iter().for_each(|folder| disk.folder(folder));
    knows_all(&mut desk);
    desk
}
/// Judged by the files alone: a chat is found with all that was said in one of this account's files under its name, in its order: in the
/// one with more, and a packed one only counts alone. What another account has under that name is nowhere in it.
fn is_what_was_written(desk: &Desk, written: &Written) -> Result<(), TestCaseError> {
    let said = |file: usize| -> Vec<&str> {
        let text = written.0.get(&file).map_or("", |text| text);
        let word = |line: &str| [&WORDS[..], &["kappa"]].concat().into_iter().find(|word| line.contains(&format!("\"{word}\"")));
        // (without its first line one of Codex's is none, and a line that isn't whole is none)
        let is_one = !(8..10).contains(&file) || text.starts_with("{\"payload\":{\"cwd\"");
        text.lines().filter(|line| is_one && serde_json::from_str::<Value>(line).is_ok()).filter_map(word).collect()
    };
    for (account, harness, name, own) in CHATS {
        let is = look(desk, |index| {
            let mut found = index.snapshot(&sees(harness, account), Some((harness, name)), 9, LIMITS).unwrap().0;
            found.query("SELECT body FROM events ORDER BY seq", || false).unwrap().rows
        });
        let is: Vec<String> = is.iter().map(|row| format!("{:?}", row[0])).collect();
        let more = |file: &usize| (*file != 9, written.0[file].len());
        let most = own.clone().filter(|file| !said(*file).is_empty()).map(|file| more(&file)).max();
        // (two can be as long: then it is the one that was written last, or read last)
        let mut wins = own.filter(|file| !said(*file).is_empty() && Some(more(file)) == most).map(said).peekable();
        let is_one = |said: Vec<&str>| is.len() == said.len() && said.iter().zip(&is).all(|(word, is)| is.contains(word));
        prop_assert!(if wins.peek().is_none() { is.is_empty() } else { wins.any(is_one) }, "{account} {name}: {is:?}");
    }
    Ok(())
}
fn comes_to_the_same(all: &[Does]) -> Result<(), TestCaseError> {
    let (mut desk, mut written) = (a_world(), Written::default());
    desk.there.0.borrow_mut().wall = (1_796_119_200 + 400 * DAY) * 1000;
    all.iter().chain([&Does::Expires(false)]).for_each(|does| happens(&mut desk, &mut written, does));
    builds_more(&mut desk);
    let (is, anew) = (all_in(&desk), all_anew(&desk));
    is_what_was_written(&desk, &written)?;
    prop_assert_eq!(is, anew);
    // and then there is nothing left to do but to look
    let folders = 4;
    prop_assert_eq!(builds_more(&mut desk), folders + 2);
    Ok(())
}
proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(6) })]
    #[test]
    fn by_steps_in_any_order_it_comes_to_the_same_as_at_once(all in prop::collection::vec(does(), 1..40)) {
        comes_to_the_same(&all)?;
    }
}
proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    #[ignore = "the same for long: as many as PROPTEST_CASES says"]
    fn the_same_many_times(all in prop::collection::vec(does(), 1..80)) {
        comes_to_the_same(&all)?;
    }
}

/// So many steps are killed, one after the other, and in the middle: what a step did is there, or nothing of it.
#[test]
fn killed_after_every_step_it_goes_on_where_it_was() {
    let mut desk = a_world();
    let long: Vec<_> = (0..24).flat_map(|n| [json!({"type": "nothing", "data": "x".repeat(50_000)}), claude(&format!("alpha number{n}"))]).collect();
    disk(&desk).put(FILES[0], lines(&long));
    let mut taken = 0;
    // (the first steps look into the folders)
    while steps(&mut desk, 7) == 7 && indexed(desk.model()).is_some() {
        desk.restart(Ends::Killed);
        knows_all(&mut desk);
        taken += 1;
        assert!(taken < 20, "it begins anew each time");
    }
    assert!(taken > 3, "this chat takes a few steps");
    assert_eq!(all_in(&desk), all_anew(&desk));
    assert_eq!((only(&desk).turns, finds(&desk, &Sees::everything(), "number23").len()), (24, 1));
}

/// What the random ones do too seldom: a line comes in two parts, and somebody changes a word far before the end, where nobody reads on.
#[test]
fn a_line_is_read_once_it_is_whole_and_a_change_is_seen_wherever_it_is() {
    let mut desk = a_world();
    let long = json!({"type": "nothing", "data": "x".repeat(50_000)});
    let text = lines(&[claude("title"), claude("alpha"), long.clone(), long.clone(), long, claude("gamma"), claude("omega")]);
    let mut reads = |text: &str| {
        disk(&desk).put(FILES[0], text);
        builds_more(&mut desk);
        ["alpha", "kappa", "gamma", "omega"].map(|word| finds(&desk, &Sees::everything(), word).first().map(|(_, turn)| *turn))
    };
    assert_eq!(reads(&text[..text.len() - 9]), [Some(2), None, Some(3), None]);
    // (now there is nothing new but a part of a line)
    assert_eq!(reads(&text[..text.len() - 5]), [Some(2), None, Some(3), None]);
    assert_eq!(reads(&text), [Some(2), None, Some(3), Some(4)]);
    assert_eq!(reads(&text.replace("alpha", "kappa")), [None, Some(2), Some(3), Some(4)]);
}

// ---- whose it is

#[test]
fn each_account_has_its_own_copy_of_a_chat_and_it_keeps_its_project() {
    let mut desk = a_world();
    let disk = disk(&desk);
    // a worktree of the site, and in it a part of it
    repository(&disk, "/w/site", &["/w/fix"]);
    disk.folder("/w/fix/shop");
    let text = lines(&[claude_in("/w/fix/shop", true, "alpha"), claude_in("/w/fix/shop", false, "gamma")]);
    // two files of one account, one of another, and a link to all of the first
    [0, 1, 2].iter().for_each(|file| disk.put(FILES[*file], text.clone()));
    disk.link("/c", "/a");
    let accounts = ["/a", "/b", "/c"];
    knows(&mut desk, &accounts.map(|account| chats_in(Harness::Claude, account)));
    builds(&mut desk);
    let of = |desk: &Desk, account: &str| look(desk, |index| listed(index, &sees(Harness::Claude, account)));
    for account in accounts {
        let chats = of(&desk, account);
        assert_eq!(chats.iter().map(|it| (&it.owner, it.turns)).collect::<Vec<_>>(), [(&project("/w/site/shop"), 2)], "{account}");
        assert_eq!(finds(&desk, &sees(Harness::Claude, account), "gamma"), [("c1".into(), 2)]);
    }
    assert_eq!(names(&desk, &Sees::everything()), ["c1"; 3]);
    // the worktree goes, and then the files of an account
    disk.delete("/w/fix");
    disk.delete(FILES[2]);
    for anew in [false, true] {
        desk.does(|cx| looks(cx, anew));
        builds(&mut desk);
        assert_eq!(accounts.map(|account| of(&desk, account).len()), [1, 0, 1]);
        assert_eq!(of(&desk, "/a")[0].owner, project("/w/site/shop"), "{anew}");
    }
}

#[test]
fn a_worktree_that_was_gone_before_is_known_by_who_worked_there_and_a_lie_is_not_believed() {
    let mut desk = a_world();
    let disk = disk(&desk);
    repository(&disk, "/w/site", &["/w/gone"]);
    projects(&mut desk, ["/w/gone"]);
    disk.delete("/w/gone");
    // it says that it is one of the site's, and the site doesn't
    disk.put("/w/liar/.git", "gitdir: /w/site/.git/worktrees/liar\n");
    // (what is begun where chats run is in no project)
    disk.folder("/w/chats");
    desk.does(|cx| workspace::holds(cx, [(Held::Chats, at("/w/chats"))]));
    for (n, (folder, name)) in [("/w/gone", "c1"), ("/w/never", "c2"), ("/w/liar", "c3"), ("/w/chats", "c4")].into_iter().enumerate() {
        disk.put(format!("/a/projects/{n}/{name}.jsonl"), lines(&[claude_in(folder, true, "alpha")]));
    }
    desk.does(|cx| looks(cx, false));
    builds(&mut desk);
    let owners = look(&desk, |index| listed(index, &Sees::everything()).into_iter().map(|it| (it.conversation, it.owner)).collect::<BTreeMap<_, _>>());
    assert_eq!(owners, [("c1".into(), project("/w/site")), ("c2".into(), Some(Owner::Unknown)), ("c3".into(), project("/w/liar")), ("c4".into(), Some(Owner::Unknown))].into());
}

/// Two projects go each to where the other was or to a new place, all in one look, and their chats go along: once, also if the core is
/// killed before anybody has told the index, and for good, also if that is built anew.
#[test]
fn the_chats_of_a_project_go_where_it_goes() {
    let mut desk = a_world();
    let disk = disk(&desk);
    projects(&mut desk, ["/w/site", "/w/shop", "/w/other"]);
    for (n, (folder, name)) in [("/w/site", "c1"), ("/w/shop", "c2"), ("/w/other", "c3")].into_iter().enumerate() {
        disk.put(format!("/a/projects/{n}/{name}.jsonl"), lines(&[claude_in(folder, true, "alpha")]));
    }
    desk.does(|cx| looks(cx, false));
    builds(&mut desk);
    let owners = |desk: &Desk| look(desk, |index| listed(index, &Sees::everything()).into_iter().map(|it| (it.conversation, it.owner)).collect::<BTreeMap<_, _>>());
    let are = |all: [&str; 3]| ["c1", "c2", "c3"].map(String::from).into_iter().zip(all.map(project)).collect::<BTreeMap<_, _>>();
    assert_eq!(owners(&desk), are(["/w/site", "/w/shop", "/w/other"]));

    disk.rename("/w/shop", "/w/store");
    disk.rename("/w/site", "/w/shop");
    disk.folder("/w/site");
    let opened = OpenIn { folder: at("/w/store"), project: None, alone: true };
    desk.does(|cx| workspace::works_in(cx, "ses_1".parse().unwrap(), Some(opened)));
    desk.later(Duration::from_secs(2));
    desk.does(|cx| workspace::seen(cx, vec![]).unwrap());
    looks_at_folders(&mut desk);
    assert_eq!(desk.model()[Memory].owed.get(&()).map(|it| it.went.len()), Some(1));
    desk.restart(Ends::Killed);
    knows_all(&mut desk);
    for anew in [false, true] {
        builds(&mut desk);
        assert_eq!(owners(&desk), are(["/w/shop", "/w/store", "/w/other"]), "{anew}");
        assert!(desk.model()[Memory].owed.is_empty());
        desk.does(|cx| looks(cx, true));
    }
}

/// Also one that goes while somebody is at work with the one before.
#[test]
fn no_project_that_went_is_forgotten() {
    let mut desk = a_world();
    projects(&mut desk, ["/w/site", "/w/shop", "/w/other"]);
    disk(&desk).put("/a/projects/1/c1.jsonl", lines(&[claude_in("/w/site", true, "alpha")]));
    disk(&desk).put("/a/projects/2/c2.jsonl", lines(&[claude_in("/w/shop", true, "alpha")]));
    builds_more(&mut desk);
    for (from, to) in [("/w/site", "/w/store"), ("/w/shop", "/w/mall")] {
        desk.does(|cx| go_along(cx, &[(at(from), at(to))]));
        assert!(desk.is_at_work("Build"));
    }
    builds(&mut desk);
    let owners: BTreeMap<_, _> = look(&desk, |index| listed(index, &Sees::everything()).into_iter().map(|it| (it.conversation, it.owner)).collect());
    assert_eq!(owners, [("c1".into(), project("/w/store")), ("c2".into(), project("/w/mall"))].into());

    // Nor is a rebuild that somebody asks for while a step takes the chats of one along. (nobody can read the first chat any more, so
    // it is only there if the old index is)
    disk(&desk).mode("/a/projects/1", 0);
    desk.does(|cx| go_along(cx, &[(at("/w/mall"), at("/w/shop"))]));
    assert!(desk.is_at_work("Build"));
    desk.does(|cx| looks(cx, true));
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["c2"]);
}

#[test]
fn two_accounts_with_other_chats_under_one_name_never_see_each_others() {
    let mut desk = a_world();
    // (they begin alike, also further than a file is compared)
    let common = [claude("common"), json!({"type": "nothing", "data": "x".repeat(70_000)})];
    disk(&desk).put(FILES[0], lines(&[&common[..], &[claude("alpha of the first")]].concat()));
    disk(&desk).put(FILES[2], lines(&[&common[..], &[claude("alpha of the second")]].concat()));
    for anew in [false, true] {
        desk.does(|cx| looks(cx, anew));
        builds(&mut desk);
        for (account, own, other) in [("/a", "first", "second"), ("/b", "second", "first")] {
            let sees = sees(Harness::Claude, account);
            assert_eq!((names(&desk, &sees).len(), finds(&desk, &sees, own).len(), finds(&desk, &sees, other).len()), (1, 1, 0), "{account} {anew}");
            assert_eq!(look(&desk, |index| index.nowhere(&sees, &[other, "common"]).unwrap()), [other]);
        }
        assert_eq!(finds(&desk, &Sees::everything(), "alpha").len(), 2);
    }
}

// ---- what counts as a chat

#[test]
fn every_harness_has_its_chats_and_helpers_hang_below_the_one_that_started_them() {
    use Harness::{Antigravity, Claude, Codex, Copilot, Pi};
    let mut desk = Desk::new();
    let disk = disk(&desk);
    disk.folder("/w/site");
    disk.put(FILES[0], lines(&[claude("alpha")]));
    let codex = Written::more(9, &[0], 0, true);
    disk.put(FILES[9], packed(codex.as_bytes()));
    let event = |kind: &str, data: Value| json!({"type": kind, "timestamp": "2026-12-01T10:00:00Z", "data": data});
    disk.put("/o/session-state/o1/events.jsonl", lines(&[event("session.start", json!({"sessionId": "o1"})), event("user.message", json!({"content": "alpha"}))]));
    disk.put("/o/session-state/o1/workspace.yaml", "id: o1\ncwd: /w/site\n");
    disk.put(FILES[10], lines(&pi("p1", "/w/site", &["alpha"])));
    disk.put("/pi/sessions/--w--/2026-12-01T10_p1/abc/run-0/session.jsonl", lines(&pi("helper", "/w/site", &["alpha delta"])));
    disk.put("/data/home/2026-12-01T11_h1.jsonl", lines(&pi("h1", "/w/site", &["alpha"])));
    let list = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/agy-sqlite/summaries.db")).unwrap();
    disk.put("/g/antigravity-cli/conversation_summaries.db", list);
    let folders = [chats_in(Claude, "/a"), chats_in(Codex, "/x"), chats_in(Copilot, "/o"), (sign_in(Pi, ""), at("/pi/sessions")), (sign_in(Pi, ""), at("/data/home")), chats_in(Antigravity, "/g")];
    knows(&mut desk, &folders);
    builds(&mut desk);
    let found: Vec<_> = finds(&desk, &Sees::everything(), "alpha").into_iter().map(|it| it.0).collect();
    assert_eq!(found, ["c1", "h1", "o1", "p1", "x1"]);
    assert_eq!(finds(&desk, &Sees::everything(), "delta"), []);
    let all = look(&desk, |index| listed(index, &Sees::everything()));
    assert!(all.iter().filter(|it| it.sign_in.harness != Antigravity).all(|it| it.owner == project("/w/site")), "{all:?}");
    assert!(all.iter().any(|it| it.sign_in.harness == Antigravity && it.title.is_some()), "{all:?}");
    let helpers = look(&desk, |index| index.helpers(&Sees::everything(), Pi, "p1").unwrap());
    assert_eq!(helpers.iter().map(|it| &*it.conversation).collect::<Vec<_>>(), ["helper"]);
    // and nobody reads any of them again
    assert_eq!(builds_more(&mut desk), folders.len() + 2);
}

#[test]
fn a_programs_chats_are_none_until_a_person_goes_on_with_one() {
    let mut desk = a_world();
    let disk = disk(&desk);
    let by_program = |text: &str| json!({"type": "user", "entrypoint": "sdk-ts", "cwd": "/w/site", "message": {"role": "user", "content": text}});
    let long: Vec<_> = (0..200).map(|n| by_program(&format!("alpha {n} {}", "x".repeat(1000)))).collect();
    disk.put(FILES[0], lines(&long));
    disk.put(FILES[4], lines(&[by_program("alpha")]));
    // (and one that nobody has said anything in)
    disk.put(FILES[10], lines(&pi("p1", "/w/site", &[])));
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), [""; 0]);
    let mut by_person = claude("gamma");
    by_person["entrypoint"] = json!("cli");
    disk.put(FILES[0], lines(&[long, vec![by_person.clone()]].concat()));
    disk.put(FILES[4], lines(&[by_program("alpha"), by_person]));
    builds_more(&mut desk);
    assert_eq!((names(&desk, &Sees::everything()), finds(&desk, &Sees::everything(), "gamma").len()), (vec!["c1".to_owned(), "c2".into()], 2));
}

/// What can't be read now was read before, and that stays.
#[test]
fn nothing_is_gone_because_nobody_could_look() {
    let mut desk = a_world();
    let disk = disk(&desk);
    disk.put(FILES[0], lines(&[claude("alpha")]));
    disk.put(FILES[5], lines(&[claude("alpha")]));
    builds(&mut desk);
    let both = ["c1", "c2"];
    let still = |desk: &mut Desk, wanted: &[&str], what: &str| {
        builds_more(desk);
        assert_eq!(names(desk, &Sees::everything()), wanted, "{what}");
        assert_eq!(finds(desk, &Sees::everything(), "alpha").len(), wanted.len(), "{what}");
    };
    disk.mode("/a/projects/one", 0);
    still(&mut desk, &both, "one folder can't be read");
    disk.mode("/a/projects/one", 0o755);
    disk.put(FILES[0], lines(&[claude("alpha"), claude("gamma")]));
    disk.mode(FILES[0], 0);
    still(&mut desk, &both, "a file can't be read");
    disk.mode(FILES[0], 0o644);
    still(&mut desk, &both, "it can be read again");
    assert_eq!(finds(&desk, &Sees::everything(), "gamma").len(), 1, "what was written meanwhile is read");
    disk.rename("/a", "/elsewhere");
    still(&mut desk, &both, "the disk with the account isn't there");
    disk.rename("/elsewhere", "/a");
    disk.rename("/a/projects", "/a/other");
    still(&mut desk, &[], "the account is there and has no chats any more");
    disk.rename("/a/other", "/a/projects");
    still(&mut desk, &both, "they are back");
    // nobody has this account any more
    knows(&mut desk, &[chats_in(Harness::Claude, "/b")]);
    still(&mut desk, &[], "its folder is nobody's");
}

fn keeps_for(desk: &mut Desk, days: u32) {
    desk.does(|cx| drop(MemorySetRetention { days }.run(cx).unwrap()));
}
/// As the user sees it now: how many chats, and how many with these words.
fn user_finds(desk: &mut Desk) -> (usize, usize, usize) {
    let mut user = Sees::nothing();
    desk.does(|cx| user = super::finds(cx.model, cx.now(), &memory::unasked(cx.model, &Caller::UserHere {})));
    (names(desk, &user).len(), finds(desk, &user, "title").len(), finds(desk, &user, "alpha").len())
}

/// What is too old is on the lists, and nothing of it is found.
#[test]
fn how_long_chats_are_kept_holds_with_the_next_round_whoever_was_killed() {
    let mut desk = a_world();
    let disk = disk(&desk);
    disk.put(FILES[0], lines(&[claude("a title"), claude("alpha")]));
    // (by its last message: its file is as new as any)
    desk.there.0.borrow_mut().wall = (1_796_119_200 + 400 * DAY) * 1000;
    let keeps = |desk: &mut Desk, days: u32| {
        keeps_for(desk, days);
        builds(desk);
        user_finds(desk)
    };
    assert_eq!(keeps(&mut desk, 365), (1, 0, 0));
    assert_eq!(keeps(&mut desk, 0), (1, 1, 1));
    assert_eq!(keeps(&mut desk, 500), (1, 1, 1));
    assert_eq!(keeps(&mut desk, 365), (1, 0, 0));
    // the user keeps more, and the core is killed before anybody could do anything about it: the next one finds it out by itself
    keeps_for(&mut desk, 0);
    desk.restart(Ends::Killed);
    knows_all(&mut desk);
    builds(&mut desk);
    assert_eq!(finds(&desk, &Sees::everything(), "alpha").len(), 1);
}

/// The clock of the machine is a year ahead for a while: all is read anew once it is right again.
#[test]
fn a_clock_that_jumps_ahead_and_back_loses_nothing_for_good() {
    let mut desk = a_world();
    disk(&desk).put(FILES[0], lines(&[claude("a title"), claude("alpha")]));
    builds(&mut desk);
    let mut at = |days: i64| {
        desk.there.0.borrow_mut().wall = (1_796_119_200 + days * DAY) * 1000;
        // (with the next question, and before anybody has looked)
        let at_once = user_finds(&mut desk);
        builds_more(&mut desk);
        (at_once, user_finds(&mut desk))
    };
    assert_eq!(at(10), ((1, 1, 1), (1, 1, 1)));
    assert_eq!(at(400), ((1, 0, 0), (1, 0, 0)));
    assert_eq!(at(10), ((1, 0, 0), (1, 1, 1)));
}

// ---- when, and how much at a time

#[test]
fn it_is_built_when_there_is_a_reason() {
    let mut desk = Desk::new();
    desk.is_needed();
    desk.later(REGULARLY * 2);
    assert!(!desk.is_at_work("Build"), "nobody has said where there are chats");
    desk.does(has_more);
    assert_eq!(indexed(desk.model()), None);
    disk(&desk).put(FILES[0], lines(&[claude("alpha")]));
    knows_all(&mut desk);
    builds(&mut desk);
    // the same folders once more are no reason
    knows_all(&mut desk);
    assert!(!desk.is_at_work("Build"));
    // two signs are one round, half a minute after the last one
    desk.does(has_more);
    desk.later(APART / 2);
    desk.does(has_more);
    assert!(!desk.is_at_work("Build"));
    desk.later(APART / 2);
    assert!(desk.is_at_work("Build"));
    // one during a round is a reason for the next one
    desk.does(has_more);
    builds(&mut desk);
    desk.later(APART);
    assert!(desk.is_at_work("Build"));
    builds(&mut desk);
    // and a while after the last one it is soon
    desk.later(APART * 3);
    desk.does(has_more);
    desk.later(SOON);
    assert!(desk.is_at_work("Build"));
    builds(&mut desk);
    desk.later(REGULARLY - SOON);
    assert!(!desk.is_at_work("Build"));
    desk.later(SOON);
    assert!(desk.is_at_work("Build"));
}

#[derive(Debug, PartialEq)]
struct Search;
impl Work for Search {
    type Made = ();
    const POOL: Pool = Pool::Index;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(5);
    fn work(self, _: &mut dyn Outside) -> Result<(), Refusal> {
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Searched;
impl Step for Searched {
    type Came = ();
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}
impl Unasked for Searched {}

#[test]
fn a_search_waits_for_one_step_and_hears_how_far_it_is() {
    let mut desk = a_world();
    let long: Vec<_> = (0..20).map(|n| json!({"type": "user", "cwd": "/w/site", "message": {"role": "user", "content": format!("alpha{n} {}", "x".repeat(50_000))}})).collect();
    disk(&desk).put(FILES[0], lines(&long));
    steps(&mut desk, 6);
    let mut before = 0;
    for _ in 0..3 {
        desk.does(|cx| cx.begin(on::work(Search), Searched).unwrap());
        desk.works("Build");
        assert!(desk.is_at_work("Search"));
        desk.works("Search");
        let now = indexed(desk.model()).expect("there is more");
        assert!(before < now && now < 1000, "{before} {now}");
        assert_eq!(finds(&desk, &Sees::everything(), "alpha0").len(), 1);
        before = now;
    }
    builds(&mut desk);
    assert_eq!((indexed(desk.model()), searched(desk.model())), (None, None));
    // in words: an older one is there already, and then all are read from the newest on
    disk(&desk).put(FILES[4], lines(&long));
    for (anew, words) in [(false, "Searched so far: 1 of 2 chats."), (true, "Searched so far: the newest 1 of 2 chats.")] {
        desk.does(|cx| looks(cx, anew));
        let said = (0..100).find_map(|_| (steps(&mut desk, 1), searched(desk.model())).1.filter(|it| it.contains("1 of 2")));
        assert_eq!(said.as_deref(), Some(words));
        builds(&mut desk);
    }
}

#[test]
fn the_rebuild_command_really_refreshes_or_empties() {
    let mut desk = a_world();
    let d = disk(&desk);
    d.put(FILES[0], lines(&[claude("alpha")]));
    builds(&mut desk);
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Settings]);

    d.put(FILES[4], lines(&[claude("gamma")]));
    desk.asks(&mut window, MemoryRebuild { from_scratch: Some(false) });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["c1", "c2"]);

    d.mode("/a/projects/one", 0);
    desk.asks(&mut window, MemoryRebuild { from_scratch: None });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["c1", "c2"]);

    desk.asks(&mut window, MemoryRebuild { from_scratch: Some(true) });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    builds(&mut desk);
    assert!(names(&desk, &Sees::everything()).is_empty());
    // once more, while it is at it: what the first one was about to do counts for nothing
    d.mode("/a/projects/one", 0o755);
    for _ in 0..2 {
        desk.asks(&mut window, MemoryRebuild { from_scratch: Some(true) });
        assert_eq!(desk.answer(&mut window), Heard::Done);
    }
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["c1", "c2"]);
}

/// Whoever was told that the index is thrown away can rely on it, also if the core is killed before anybody has begun with that, or while
/// somebody is at it, or if nothing can be done just then. It is done once.
#[test]
fn a_rebuild_that_was_answered_is_done_by_the_next_core() {
    for steps_before in 0..3 {
        let mut desk = a_world();
        let d = disk(&desk);
        d.put(FILES[0], lines(&[claude("alpha")]));
        builds(&mut desk);
        // (nobody can read it any more, so it is only there if the old index is)
        d.mode("/a/projects/one", 0);
        let mut window = desk.window();
        desk.asks(&mut window, MemoryRebuild { from_scratch: Some(true) });
        assert_eq!(desk.answer(&mut window), Heard::Done);
        steps(&mut desk, steps_before);
        assert_eq!(desk.model()[Memory].owed.is_empty(), steps_before > 0);
        desk.restart(Ends::Killed);
        knows_all(&mut desk);
        builds(&mut desk);
        assert_eq!(names(&desk, &Sees::everything()), [""; 0], "killed after {steps_before} steps");
        d.mode("/a/projects/one", 0o755);
        builds_more(&mut desk);
        d.mode("/a/projects/one", 0);
        desk.restart(Ends::Killed);
        knows_all(&mut desk);
        builds(&mut desk);
        assert_eq!(names(&desk, &Sees::everything()), ["c1"], "only once");
    }
}

/// Whatever becomes of the databases, all is read once they are well.
#[test]
fn a_broken_index_is_made_anew_and_a_full_disk_is_waited_for() {
    let mut desk = a_world();
    desk.is_needed();
    disk(&desk).put(FILES[0], lines(&[claude("alpha")]));
    builds(&mut desk);
    look(&desk, Index::is_spoiled);
    disk(&desk).put(FILES[0], lines(&[claude("alpha"), claude("gamma")]));
    // it is thrown away in the middle of a round, and there is a new one at once
    desk.does(|cx| looks(cx, false));
    builds(&mut desk);
    assert_eq!(finds(&desk, &Sees::everything(), "gamma").len(), 1);
    // nobody can open it, and then there is no room in it
    let refuses = |is_full: bool| Refusal::new(if is_full { ErrorCode::DiskFull } else { ErrorCode::NotReadable }, "Not now.");
    for is_full in [false, true] {
        let word = if is_full { "omega" } else { "delta" };
        // (a long one: there is always room for some more in the pages that it has)
        disk(&desk).put(FILES[4], lines(&[claude(word), claude(&"other words ".repeat(5000))]));
        desk.does(has_more);
        desk.there.0.borrow_mut().index_refuses = (!is_full).then(|| refuses(false));
        desk.there.0.borrow_mut().trouble = is_full.then(|| refuses(true));
        desk.later(APART);
        assert!(steps(&mut desk, 100) > 0);
        assert!(finds(&desk, &Sees::everything(), word).is_empty());
        let mut world = desk.there.0.borrow_mut();
        (world.index_refuses, world.trouble) = (None, None);
        drop(world);
        desk.later(REGULARLY);
        builds(&mut desk);
        assert_eq!(finds(&desk, &Sees::everything(), word).len(), 1, "{is_full}");
    }
    // the user wants it built anew, and it can't be opened just then: that is still to be done
    disk(&desk).mode("/a/projects/one", 0);
    desk.there.0.borrow_mut().index_refuses = Some(refuses(false));
    desk.does(|cx| looks(cx, true));
    assert_eq!(steps(&mut desk, 9), 1);
    desk.there.0.borrow_mut().index_refuses = None;
    desk.later(REGULARLY);
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), [""; 0]);
    // it is broken again and again: once more is too often. (Its worker never comes back here)
    let does = |desk: &Desk| desk.model()[Memory].index.get(&()).unwrap().does;
    desk.does(|cx| looks(cx, false));
    for was_broken in [false, true] {
        assert_eq!(does(&desk), super::Does::Works { was_broken });
        desk.there.0.borrow_mut().jobs.clear();
        desk.does(|cx| assert!(Built { did: Owed::default() }.go_on(cx, Ok(Came::Broken)).is_ok()));
    }
    assert!(matches!(does(&desk), super::Does::Rests { .. }));
}

/// Anybody else would wait for a search, or break one.
#[test]
#[should_panic(expected = "only one job at a time has the memory's databases")]
fn no_other_work_has_the_databases() {
    let mut worker = crate::engine::testing::a_worker(crate::engine::testing::disk::Disk::default().files());
    let _ = worker.index();
}

/// The same work on this machine's disk, in steps as they are there: a chat that goes on, one in a folder that a link leads to, and one
/// that a link in it leads out of.
#[test]
fn on_a_real_disk() {
    use crate::engine::testing::{a_worker_in, disk};
    let folder = tempfile::tempdir().unwrap();
    // (on a Mac there is a link above it)
    let home = folder.path().canonicalize().unwrap();
    let put = |path: &str, text: &str| {
        let path = home.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let mut outside = a_worker_in(Pool::Index, disk::real(&home, &disk::Steps::default()));
    let in_home = |path: &str| at(home.join(path).to_str().unwrap());
    let site = home.join("site").to_str().unwrap().to_owned();
    std::fs::create_dir(&site).unwrap();
    let mut text = lines(&(0..6).flat_map(|n| [json!({"type": "nothing", "data": "x".repeat(60_000)}), claude_in(&site, true, &format!("alpha{n}"))]).collect::<Vec<_>>());
    put(".claude/projects/one/c1.jsonl", &text);
    put("elsewhere/c2.jsonl", &lines(&[claude_in(&site, true, "gamma")]));
    std::os::unix::fs::symlink(home.join("elsewhere/c2.jsonl"), home.join(".claude/projects/one/c2.jsonl")).unwrap();
    std::os::unix::fs::symlink(home.join(".claude"), home.join("linked")).unwrap();
    assert!(outside.files().at(&in_home("linked"), Last::Followed).unwrap().is.is_some());
    let folders = [".claude", "linked"].map(|account| ChatsIn { harness: Harness::Claude, account: Some(in_home(account)), folder: in_home(&format!("{account}/projects")) });
    let mains = workspace::mains_for_a_worker(Desk::new().model());
    let all = |outside: &mut dyn Outside| {
        let (mut does, mut steps) = (Part::Begins { owed: Owed::default(), folders: folders.clone().into(), keeps: Keeps { since: 0, pieces: PIECES_MAX } }, 0);
        loop {
            does = match (Build { does, mains: mains.clone() }).work(outside).unwrap() {
                Came::Goes(round) => Part::GoesOn(round),
                Came::Rests(_) => return steps,
                Came::Broken => panic!("it is damaged"),
            };
            outside.index().unwrap().check().unwrap();
            steps += 1;
        }
    };
    assert!(all(&mut outside) > 5);
    text += &lines(&[claude_in(&site, true, "omega")]);
    put(".claude/projects/one/c1.jsonl", &text);
    all(&mut outside);
    let index = outside.index().unwrap();
    let chats = listed(index, &Sees::everything());
    assert_eq!(chats.iter().map(|it| (&*it.conversation, it.turns, it.owner.clone())).collect::<Vec<_>>(), [("c1", 7, project(&site)), ("c1", 7, project(&site))]);
    assert_eq!(listed(index, &sees(Harness::Claude, in_home("linked").path().to_str().unwrap())).len(), 1);
    assert_eq!(index.search(&Sees::everything(), &["omega"], &Filter::default(), 0, 9).unwrap()[0].turn, 7);
}

// ---- secrets

/// Not a byte of one is in either file, and not in their logs.
#[test]
fn no_secret_is_in_the_databases() {
    let folder = tempfile::tempdir().unwrap();
    let mut desk = a_world();
    desk.there.0.borrow_mut().index = Some(Index::open(folder.path(), Duration::ZERO).unwrap());
    let cut = |by: usize| format!("{}{SECRET} zeta", "x ".repeat(by));
    let call = json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "1", "name": "Bash", "input": {"command": format!("curl -H {SECRET} zeta")}}]}});
    let came = json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "1", "is_error": true, "content": format!("error: {SECRET} zeta")}]}});
    let title = json!({"type": "custom-title", "customTitle": format!("zeta {SECRET}")});
    // (at the end of a title, and where a piece is cut)
    let said = [claude(&cut(30)), claude(&cut(990)), claude(&cut(995)), claude(&cut(998)), call, came, title];
    disk(&desk).put(FILES[0], lines(&said));
    disk(&desk).put(FILES[10], lines(&pi("p1", "/w/site", &[&cut(30)])));
    // a line that isn't whole yet: a stored state that knew it would have it
    disk(&desk).put(FILES[4], format!("{}{}", lines(&[claude("zeta")]), claude(&cut(3))));
    builds(&mut desk);
    assert_eq!(finds(&desk, &Sees::everything(), "zeta").len(), 3);
    let has = |file: &Path| std::fs::read(file).unwrap().windows(12).any(|part| part == &SECRET.as_bytes()[4..16]);
    let files: Vec<_> = std::fs::read_dir(folder.path()).unwrap().map(|it| it.unwrap().path()).collect();
    assert!(files.len() >= 4, "{files:?}");
    files.iter().for_each(|file| assert!(!has(file), "{file:?}"));
    // (and it would be found if it were there)
    std::fs::write(folder.path().join("own"), SECRET).unwrap();
    assert!(has(&folder.path().join("own")));
    let files = look(&desk, |index| index.files_of(&Sees::everything(), &ChatRef { harness: Harness::Pi, conversation: "p1".into() }).unwrap());
    assert_eq!(files[0].is.path, FILES[10]);
}

// ---- the first review

#[test]
fn a_copy_under_another_account_is_not_a_path_of_mine() {
    let mut desk = a_world();
    let text = lines(&[claude("alpha")]);
    disk(&desk).put(FILES[0], text.clone());
    disk(&desk).put(FILES[2], text);
    builds(&mut desk);
    for (account, path) in [("/a", FILES[0]), ("/b", FILES[2])] {
        let mine = sees(Harness::Claude, account);
        let chat = ChatRef { harness: Harness::Claude, conversation: "c1".into() };
        let files = look(&desk, |index| index.files_of(&mine, &chat).unwrap());
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].is.path, path);
    }
}

#[test]
fn a_dangling_root_link_is_not_a_removed_account() {
    let mut desk = Desk::new();
    let disk = disk(&desk);
    disk.folder("/w/site");
    disk.put("/device/projects/one/c1.jsonl", lines(&[claude("alpha")]));
    disk.link("/a", "/device");
    knows(&mut desk, &[chats_in(Harness::Claude, "/a")]);
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["c1"]);
    disk.rename("/device", "/away");
    builds_more(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["c1"]);
    disk.rename("/away", "/device");
    builds_more(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["c1"]);
}

#[test]
fn retention_during_rebuild_does_not_abandon_the_other_folders() {
    let mut desk = a_world();
    disk(&desk).put(FILES[10], lines(&pi("p1", "/w/site", &["alpha"])));
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["p1"]);
    desk.does(|cx| looks(cx, true));
    assert_eq!(steps(&mut desk, 1), 1);
    keeps_for(&mut desk, 0);
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["p1"]);
    assert_eq!(finds(&desk, &Sees::everything(), "alpha").len(), 1);
}

#[test]
fn finding_the_first_utterance_is_itself_bounded_work() {
    let mut desk = a_world();
    let mut all = vec![json!({"type": "nothing", "data": "x".repeat(50_000)}); 30];
    all.push(claude("alpha"));
    disk(&desk).put(FILES[0], lines(&all));
    assert_eq!(steps(&mut desk, 5), 5);
    assert!(indexed(desk.model()).is_some());
    desk.works("Build");
    assert!(indexed(desk.model()).is_some(), "one step read the whole file");
    builds(&mut desk);
    assert_eq!(finds(&desk, &Sees::everything(), "alpha").len(), 1);
}

#[test]
fn a_packed_chat_does_not_end_at_the_input_buffer_limit() {
    let mut desk = a_world();
    let mut text = Written::more(9, &[0], 0, true);
    let padding = lines(&[json!({"type": "nothing", "data": "x".repeat(60_000)})]);
    while text.len() < (64 << 20) + 100_000 {
        text.push_str(&padding);
    }
    text.push_str(&Written::more(9, &[3], 0, false));
    let bytes = packed(text.as_bytes());
    assert!(bytes.len() > (64 << 20));
    disk(&desk).put(FILES[9], bytes);
    builds(&mut desk);
    assert_eq!(finds(&desk, &Sees::everything(), "alpha").len(), 1);
    assert_eq!(finds(&desk, &Sees::everything(), "omega").len(), 1);
}

#[test]
fn an_account_alias_is_not_a_link_to_another_accounts_chats() {
    let mut desk = Desk::new();
    let d = disk(&desk);
    d.folder("/w/site");
    d.folder("/a");
    d.put("/b/projects/one/c1.jsonl", lines(&[claude("bravoonly")]));
    d.link("/a/projects", "/b/projects");
    d.link("/alias", "/b");
    knows(&mut desk, &[chats_in(Harness::Claude, "/a"), chats_in(Harness::Claude, "/alias")]);
    builds(&mut desk);
    assert_eq!(finds(&desk, &sees(Harness::Claude, "/a"), "bravoonly").len(), 0);
    assert_eq!(finds(&desk, &sees(Harness::Claude, "/alias"), "bravoonly").len(), 1);
}

#[test]
fn an_expired_chat_still_has_its_last_title_and_model() {
    let mut desk = a_world();
    let mut text = pi("p1", "/w/site", &["opening"]);
    text.extend((0..6).map(|_| json!({"type":"nothing","data":"x".repeat(30000)})));
    text.push(json!({"type":"session_info","name":"Last title"}));
    text.push(json!({"type":"model_change","modelId":"final-model"}));
    disk(&desk).put(FILES[10], lines(&text));
    desk.there.0.borrow_mut().wall = 2_000_000_000_000;
    desk.does(|cx| looks(cx, false));
    builds(&mut desk);
    let chat = only(&desk);
    assert_eq!(chat.title.as_deref(), Some("Last title"));
    assert_eq!(chat.model, "final-model");
    assert!(finds(&desk, &Sees::everything(), "opening").is_empty());
}

#[test]
fn a_complete_last_record_needs_no_newline_and_is_not_counted_twice() {
    let mut desk = a_world();
    let text = lines(&[claude("heading"), claude("endmarker")]);
    disk(&desk).put(FILES[0], text.trim_end().as_bytes().to_vec());
    builds(&mut desk);
    assert_eq!(finds(&desk, &Sees::everything(), "endmarker"), [("c1".into(), 2)]);
    disk(&desk).put(FILES[0], format!("{text}{}", lines(&[claude("nextmarker")])));
    builds_more(&mut desk);
    assert_eq!(only(&desk).turns, 3);
    assert_eq!(finds(&desk, &Sees::everything(), "nextmarker"), [("c1".into(), 3)]);
    let events = look(&desk, |index| index.snapshot(&Sees::everything(), None, 9, LIMITS).unwrap().0.query("SELECT body FROM events", || false).unwrap().rows);
    assert_eq!(events.len(), 3, "{events:?}");
}

#[test]
fn a_cut_packed_chat_is_not_a_complete_new_chat() {
    let mut desk = a_world();
    let mut bytes = packed(Written::more(9, &[0, 1], 0, true).as_bytes());
    bytes.truncate(bytes.len() - 8);
    disk(&desk).put(FILES[9], bytes);
    builds(&mut desk);
    assert!(names(&desk, &Sees::everything()).is_empty());
    // nor is one that takes many steps, before anybody has seen its end
    let long = packed((Written::more(9, &[0, 1], 0, true) + &Written::more(9, &[], 40, false)).as_bytes());
    disk(&desk).put(FILES[9], long[..long.len() - 8].to_vec());
    desk.does(has_more);
    desk.later(APART);
    let mut taken = 0;
    while steps(&mut desk, 1) == 1 {
        assert!(names(&desk, &Sees::everything()).is_empty());
        taken += 1;
    }
    assert!(taken > 8, "{taken}");
    disk(&desk).put(FILES[9], packed(Written::more(9, &[0, 1], 0, true).as_bytes()));
    builds_more(&mut desk);
    assert_eq!(only(&desk).turns, 2);
}

#[test]
fn provenance_is_of_the_whole_file_not_its_last_step() {
    let mut desk = a_world();
    let sdk = json!({"type":"user","entrypoint":"sdk-ts","cwd":"/w/site",
                     "message":{"role":"user","content":"opening"}});
    let mut only_sdk = vec![sdk.clone()];
    only_sdk.extend((0..8).map(|_| claude(&"x".repeat(30000))));
    disk(&desk).put(FILES[0], lines(&only_sdk));

    let mut mixed = vec![sdk];
    let pad = json!({"type":"nothing","data":"x".repeat(30000)});
    mixed.extend(std::iter::repeat_n(pad.clone(), 6));
    let mut human = claude("middlemarker");
    human["entrypoint"] = json!("cli");
    mixed.push(human);
    mixed.extend(std::iter::repeat_n(pad, 6));
    disk(&desk).put(FILES[4], lines(&mixed));

    disk(&desk).put(FILES[8], format!("not json\n{}", Written::more(8, &[0], 0, true)));
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["c2"]);
    assert_eq!(finds(&desk, &Sees::everything(), "middlemarker").len(), 1);
}

#[test]
fn a_helper_belongs_to_the_chat_in_the_parent_file() {
    let mut desk = a_world();
    let d = disk(&desk);
    d.put("/pi/sessions/--w--/parent-sess.jsonl", lines(&pi("p1", "/w/site", &["parent"])));
    let mut helper = pi("r1", "/w/site", &["helpermarker"]);
    helper[0]["agentRole"] = json!("deckhand.reviewer");
    d.put("/pi/sessions/--w--/parent-sess/review/run-1/session.jsonl", lines(&helper));
    builds(&mut desk);
    let helpers = look(&desk, |i| i.helpers(&Sees::everything(), Harness::Pi, "p1").unwrap());
    assert_eq!(helpers.len(), 1);
    assert_eq!((&*helpers[0].conversation, &*helpers[0].role), ("r1", "deckhand.reviewer"));
    assert!(finds(&desk, &Sees::everything(), "helpermarker").is_empty());
}

#[test]
fn claudes_nested_helper_is_not_an_independent_chat() {
    let mut desk = a_world();
    let d = disk(&desk);
    d.put(FILES[0], lines(&[claude("parent")]));
    let mut child = claude("childmarker");
    child["isSidechain"] = json!(true);
    d.put("/a/projects/one/c1/subagents/agent-1.jsonl", lines(&[child]));
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["c1"]);
    assert!(finds(&desk, &Sees::everything(), "childmarker").is_empty());
    let helpers = look(&desk, |i| i.helpers(&Sees::everything(), Harness::Claude, "c1").unwrap());
    assert_eq!(helpers.len(), 1);
}

#[test]
fn a_user_can_still_ask_what_a_chat_cost_and_what_went_wrong() {
    let mut desk = a_world();
    let mut text = pi("p1", "/w/site", &["Review the widget"]);
    text.push(json!({"type":"message","message":{"role":"assistant",
        "timestamp":1796119200000_i64,"model":"gpt-5",
        "usage":{"input":2000,"output":400,"cacheRead":1000,"cost":{"total":0.12}},
        "content":[{"type":"toolCall","id":"x","name":"bash",
                    "arguments":{"command":"cargo test"}}]}}));
    text.push(json!({"type":"message","message":{"role":"toolResult",
        "toolCallId":"x","toolName":"bash","isError":true,"content":"Error: failed"}}));
    disk(&desk).put(FILES[10], lines(&text));
    builds(&mut desk);
    let result = look(&desk, |index| {
        let (mut copy, cut) = index.snapshot(&Sees::everything(), None, 10, LIMITS).unwrap();
        assert!(!cut);
        copy.query(
            "SELECT session_id FROM sessions WHERE tool_calls=1 AND max_err_streak=1
             AND input_tokens=2000 AND output_tokens=400 AND cache_read_tokens=1000
             AND cost_usd=0.12",
            || false,
        )
    });
    assert_eq!(result.unwrap().rows.len(), 1);
}

/// **What is found of a chat is of one text:** whoever writes a file anew, in its place or as another one, whenever they do it, nobody ever
/// finds a word of one text with the project of another, or two texts in one.
fn has_one_mark(changes: &[(u8, bool, bool)]) -> Result<(), TestCaseError> {
    let mut desk = a_world();
    let long = json!({"type": "nothing", "data": "x".repeat(50_000)});
    // each text has a mark of its own on every line, and a project
    let text = |mark: u8, lines_more: usize| {
        let word = format!("mark{mark}x");
        let mut all = pi(&word, &format!("/w/of{mark}"), &[&word]);
        (0..lines_more).for_each(|_| all.extend([long.clone(), long.clone(), pi("", "", &[&word]).remove(1)]));
        lines(&all)
    };
    (0..4).for_each(|mark| disk(&desk).folder(format!("/w/of{mark}")));
    let (mut now, mut more) = (0, 3);
    disk(&desk).put(FILES[10], text(now, more));
    for (mark, is_new_file, grows) in changes {
        // (up to 1.5 MB, so that a long history is one of many changes and not of a long file)
        if *grows && more < 15 {
            more += 1;
        } else {
            now = *mark;
        }
        let (text, is_new_file) = (text(now, more), *is_new_file);
        disk(&desk).at_call(1, move |disk| if is_new_file { disk.put_anew(FILES[10], text) } else { disk.put(FILES[10], text) });
        steps(&mut desk, 1);
        look(&desk, |index| index.check().unwrap());
        for chat in look(&desk, |index| listed(index, &Sees::everything())) {
            let mark = &chat.conversation;
            let rows = look(&desk, |index| {
                let mut found = index.snapshot(&Sees::everything(), None, 9, LIMITS).unwrap().0;
                found.query("SELECT body FROM events", || false).unwrap().rows
            });
            prop_assert!(!rows.is_empty() && rows.iter().all(|row| format!("{:?}", row[0]).contains(&**mark)), "{mark}: {rows:?}");
            prop_assert_eq!((chat.title.as_deref(), &chat.owner), (Some(&**mark), &project(&format!("/w/of{}", &mark[4..5]))));
        }
        if !desk.is_at_work("Build") {
            desk.does(|cx| looks(cx, false));
        }
    }
    builds_more(&mut desk);
    let chat = only(&desk);
    prop_assert_eq!((&*chat.conversation, chat.turns as usize), (&*format!("mark{now}x"), more + 1));
    Ok(())
}
fn changes(most: usize) -> impl Strategy<Value = Vec<(u8, bool, bool)>> {
    prop::collection::vec((0..4u8, any::<bool>(), any::<bool>()), 1..most)
}
proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(4) })]
    #[test]
    fn whoever_writes_a_chat_anew_never_mixes_two(all in changes(12)) {
        has_one_mark(&all)?;
    }
}
proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    #[ignore = "the same for long: as many as PROPTEST_CASES says"]
    fn the_same_over_long_histories(all in changes(400)) {
        has_one_mark(&all)?;
    }
}

/// The same of a packed one, of which a step reads several parts: another text comes in its place between any two of them.
#[test]
fn a_packed_chat_is_never_put_together_of_two() {
    a_packed_chat_is_of_one(3);
}
#[test]
#[ignore = "the same for long: before every call of the disk"]
fn a_packed_chat_is_never_put_together_of_two_for_long() {
    a_packed_chat_is_of_one(1);
}
/// `every`: the other text comes before every so many calls of the disk.
fn a_packed_chat_is_of_one(every: usize) {
    // (so long that the last step still reads something of the file, and not only its end)
    let text = |word: usize| packed((Written::more(9, &[word], 0, true) + &Written::more(9, &[word], 8, false)).as_bytes());
    let both = ["alpha", "gamma"];
    for call in (0..).step_by(every) {
        let mut desk = a_world();
        disk(&desk).put(FILES[9], text(0));
        let is_changed = std::rc::Rc::new(std::cell::Cell::new(false));
        let (other, changes) = (text(1), is_changed.clone());
        disk(&desk).at_call(call, move |disk| {
            changes.set(true);
            disk.put(FILES[9], other);
        });
        while steps(&mut desk, 1) == 1 {
            let found = both.map(|word| finds(&desk, &Sees::everything(), word).len());
            assert!(found != [1, 1], "changed before call {call}");
        }
        if !is_changed.get() {
            assert!(call > 20, "{call}");
            break;
        }
        builds_more(&mut desk);
        assert_eq!(both.map(|word| finds(&desk, &Sees::everything(), word).len()), [0, 1], "changed before call {call}");
    }
}

/// While a long chat is read nobody has the other account any more: that holds with the next step, and not once the round is through.
#[test]
fn an_account_that_goes_in_the_middle_of_a_round_is_gone_at_once() {
    let mut desk = a_world();
    disk(&desk).put(FILES[2], lines(&[claude("alpha")]));
    builds(&mut desk);
    let long: Vec<_> = (0..40).map(|_| json!({"type": "nothing", "data": "x".repeat(50_000)})).collect();
    disk(&desk).put(FILES[0], lines(&long));
    desk.does(|cx| looks(cx, false));
    while indexed(desk.model()).is_none_or(|of_all| of_all <= 500) {
        assert_eq!(steps(&mut desk, 1), 1);
    }
    knows(&mut desk, &[chats_in(Harness::Claude, "/a")]);
    // (the one that is on, and the next)
    assert_eq!(steps(&mut desk, 2), 2);
    assert!(finds(&desk, &Sees::everything(), "alpha").is_empty() && names(&desk, &Sees::everything()).is_empty());
}

/// Another text comes in the place of a chat, and is gone before anybody could read it.
#[test]
fn what_nobody_has_read_changes_nothing_of_what_was_read() {
    let mut desk = a_world();
    disk(&desk).put(FILES[8], Written::more(8, &[0], 0, true));
    builds(&mut desk);
    disk(&desk).put_anew(FILES[8], "no chat");
    desk.does(|cx| looks(cx, false));
    while indexed(desk.model()).is_none() {
        assert_eq!(steps(&mut desk, 1), 1);
    }
    disk(&desk).delete(FILES[8]);
    // it can't be read, and what is there is what was read: the same chat, in the same file
    builds(&mut desk);
    let named = ChatRef { harness: Harness::Codex, conversation: "x1".into() };
    let files = |desk: &Desk| look(desk, |index| index.files_of(&Sees::everything(), &named).unwrap().len());
    assert_eq!((names(&desk, &Sees::everything()), files(&desk)), (vec!["x1".to_owned()], 1));
    builds_more(&mut desk);
    assert_eq!(files(&desk), 0);
}

/// A long one is read as far as its last whole line: what is cut off there is no folder, and no reason to know nothing.
#[test]
fn what_copilot_says_beside_a_chat_is_read_in_whole_lines() {
    let whose = |beside: String| {
        let mut desk = Desk::new();
        let disk = disk(&desk);
        disk.folder("/w/site");
        disk.put("/o/session-state/o1/workspace.yaml", beside);
        disk.put("/o/session-state/o1/events.jsonl", lines(&[json!({"type": "session.start", "data": {"sessionId": "o1"}}), json!({"type": "user.message", "data": {"content": "alpha"}})]));
        knows(&mut desk, &[chats_in(Harness::Copilot, "/o")]);
        builds(&mut desk);
        look(&desk, |index| listed(index, &Sees::everything())).remove(0).owner
    };
    assert_eq!(whose("cwd: /w/site".into()), project("/w/site"));
    // the cut is in the middle of a letter, once with and once without one byte more before it
    for more in ["", "x"] {
        assert_eq!(whose(format!("cwd: /w/site\n{more}{}", "é".repeat(40_000))), project("/w/site"), "{more}");
    }
    // and in the middle of the folder, after what is one, too
    let cut = "\ncwd: /w/site";
    assert_ne!(whose(format!("{}{cut}/more\n", "x".repeat((64 << 10) - cut.len()))), project("/w/site"));
}

// ---- the second review

#[test]
fn a_configured_alias_cannot_change_an_existing_real_sign_in() {
    let mut desk = Desk::new();
    let d = disk(&desk);
    d.folder("/w/site");
    d.put("/a/projects/one/c1.jsonl", lines(&[claude("alpha")]));
    d.put("/b/projects/one/c2.jsonl", lines(&[claude("bravoonly")]));
    d.link("/current", "/a");
    knows(&mut desk, &[(sign_in(Harness::Claude, "/a"), at("/current/projects")), chats_in(Harness::Claude, "/b")]);
    builds(&mut desk);
    let a = sees(Harness::Claude, "/a");
    let b = sees(Harness::Claude, "/b");
    assert_eq!(finds(&desk, &a, "alpha").len(), 1);
    d.delete("/current");
    d.link("/current", "/b");
    builds_more(&mut desk);
    assert!(finds(&desk, &a, "bravoonly").is_empty());
    assert_eq!(finds(&desk, &b, "bravoonly").len(), 1);
}

#[test]
fn a_first_utterance_does_not_inherit_the_previous_name() {
    // (at once, or some steps later)
    for (anew, long) in [(false, 0), (false, 8), (true, 0), (true, 8)] {
        let mut desk = a_world();
        let d = disk(&desk);
        d.put(FILES[11], Written::more(11, &[0], 0, true));
        builds(&mut desk);
        assert_eq!(only(&desk).conversation, "p1");
        let other = Written::more(11, &[1; 9], long, false);
        if anew {
            d.put_anew(FILES[11], other)
        } else {
            d.put(FILES[11], other)
        }
        builds_more(&mut desk);
        let mine = Sees { speech: Those::These(vec![Owner::Project("/w/site".into())]), ..Sees::everything() };
        assert!(finds(&desk, &mine, "gamma").is_empty(), "{anew} {long}");
        assert_eq!(only(&desk).conversation, "copy");
        assert_eq!(all_in(&desk), all_anew(&desk));
    }
}

/// (The review's `an_in_place_change_during_a_check_never_shares_the_new_tail`: nobody checks in steps any more, so it changes before each
/// thing that a step asks of the disk, and also between its new text and its first block.)
#[test]
fn an_in_place_change_at_any_moment_never_shares_the_new_tail() {
    an_in_place_change(2);
}
#[test]
#[ignore = "the same for long: before every call of the disk"]
fn an_in_place_change_at_any_moment_never_shares_the_new_tail_for_long() {
    an_in_place_change(1);
}
/// `every`: it changes before every so many calls of the disk, each new text beginning at another one.
fn an_in_place_change(every: usize) {
    let text = |id: &str, folder: &str, last: Option<&str>| {
        let mut all = pi(id, folder, &["opening"]);
        all.extend(std::iter::repeat_n(json!({"type":"nothing","data":"x".repeat(50_000)}), 4));
        all.extend(last.map(|last| pi("", "", &[last]).remove(1)));
        lines(&all)
    };
    let before = text("p1", "/w/site", Some("omega"));
    let mine = Sees { speech: Those::These(vec![Owner::Project("/w/site".into())]), ..Sees::everything() };
    // (as long as the one before it, or longer: that looks as if somebody had gone on with it)
    for (n, more) in ["".into(), lines(&pi("", "", &["more"])[1..])].into_iter().enumerate() {
        let after = text("p2", "/w/shop", Some("other")) + &more;
        assert_eq!(before.len() + more.len(), after.len());
        for call in (n % every..).step_by(every) {
            let mut desk = a_world();
            let d = disk(&desk);
            d.folder("/w/shop");
            d.put(FILES[10], text("p1", "/w/site", None));
            builds(&mut desk);
            d.put(FILES[10], before.clone());
            desk.does(|cx| looks(cx, false));
            let is_changed = std::rc::Rc::new(std::cell::Cell::new(false));
            let (after, changes) = (after.clone(), is_changed.clone());
            d.at_call(call, move |disk| {
                changes.set(true);
                disk.put(FILES[10], after);
            });
            while steps(&mut desk, 1) == 1 {
                assert!(finds(&desk, &mine, "other").is_empty(), "before call {call}, and {more}");
            }
            if !is_changed.get() {
                assert!(call > 20, "{call}");
                break;
            }
            builds_more(&mut desk);
            assert_eq!((only(&desk).conversation, only(&desk).owner), ("p2".into(), project("/w/shop")), "before call {call}, and {more}");
        }
    }
}

#[test]
fn the_other_antigravity_list_takes_over_when_the_first_goes() {
    let mut desk = Desk::new();
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/agy-sqlite/summaries.db")).unwrap();
    let account = sign_in(Harness::Antigravity, "/g");
    let [cli, acp] = ["/g/antigravity-cli", "/g/antigravity-acp"].map(|folder| {
        disk(&desk).put(format!("{folder}/conversation_summaries.db"), bytes.clone());
        (account.clone(), at(folder))
    });
    // (of two that are as good the one that was read last counts: that is the one that goes)
    knows(&mut desk, &[cli.clone(), acp]);
    builds(&mut desk);
    let before = names(&desk, &Sees::everything());
    assert_eq!(before.len(), 2);
    knows(&mut desk, &[cli]);
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), before);
    builds_more(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), before);
}

#[test]
fn a_secret_in_the_accounts_folder_is_not_in_the_databases() {
    let folder = tempfile::tempdir().unwrap();
    let mut desk = Desk::new();
    desk.there.0.borrow_mut().index = Some(Index::open(folder.path(), Duration::ZERO).unwrap());
    let account = format!("/accounts/{SECRET}");
    disk(&desk).folder(format!("{account}/projects"));
    knows(&mut desk, &[chats_in(Harness::Claude, &account)]);
    builds(&mut desk);
    let marker = &SECRET.as_bytes()[4..16];
    for file in std::fs::read_dir(folder.path()).unwrap() {
        let path = file.unwrap().path();
        assert!(!std::fs::read(&path).unwrap().windows(marker.len()).any(|part| part == marker), "{path:?}");
    }
}

// ---- the last reviews

#[test]
fn an_account_inside_another_is_still_another_account() {
    let mut desk = Desk::new();
    let d = disk(&desk);
    d.folder("/w/site");
    d.put("/a/projects/one/c1.jsonl", lines(&[claude("alpha")]));
    d.put("/a/work/projects/one/c2.jsonl", lines(&[claude("bravoonly")]));
    d.link("/current", "/a");
    knows(&mut desk, &[(sign_in(Harness::Claude, "/a"), at("/current/projects")), chats_in(Harness::Claude, "/a/work")]);
    builds(&mut desk);
    let (a, work) = (sees(Harness::Claude, "/a"), sees(Harness::Claude, "/a/work"));
    assert_eq!(finds(&desk, &a, "alpha").len(), 1);
    d.delete("/current");
    d.link("/current", "/a/work");
    builds_more(&mut desk);
    assert!(finds(&desk, &a, "bravoonly").is_empty());
    assert_eq!(finds(&desk, &work, "bravoonly").len(), 1);
}

/// Whatever somebody does to a file before every step, the others are read, the round ends, and once they stop all is there. (The two last
/// reviews' `a_file_written_anew_at_every_step…` and `a_file_rewritten_between_steps…`.)
#[test]
fn a_file_that_changes_at_every_step_holds_up_nobody() {
    holds_up_nobody(0, &["another", "in its place", "grows"]);
}
#[test]
fn a_packed_file_that_changes_at_every_step_holds_up_nobody() {
    holds_up_nobody(9, &["another", "in its place"]);
}
fn holds_up_nobody(file: usize, ways: &[&str]) {
    let long = |word: &str, more: usize| lines(&[vec![claude(word); 1500], vec![json!({"type": "nothing", "data": "x".repeat(50_000)}); more]].concat());
    let packed_one = |word: &str| packed((Written::more(9, &[0], 0, true) + &Written::more(9, &[1], 40, false)).replace("gamma", word).as_bytes());
    for &what in ways {
        let mut desk = a_world();
        let d = disk(&desk);
        d.put(FILES[4], lines(&[claude("waitingmarker")]));
        let text = |n: usize| if file == 9 { packed_one("moving") } else { long("moving", if what == "another" { 0 } else { n * 4 }).into_bytes() };
        d.put(FILES[file], text(0));
        let mut taken = 0;
        while steps(&mut desk, 1) == 1 {
            taken += 1;
            assert!(taken < 60, "{file} {what}: it never rests");
            if what == "another" { d.put_anew(FILES[file], text(taken)) } else { d.put(FILES[file], text(taken)) }
        }
        assert_eq!(finds(&desk, &Sees::everything(), "waitingmarker").len(), 1, "{file} {what}");
        // the next round comes soon, without a word of anybody's, and gets it all
        desk.later(APART);
        assert!(builds(&mut desk) > 5, "{file} {what}");
        assert_eq!(finds(&desk, &Sees::everything(), "moving").len(), 1, "{file} {what}");
        assert_eq!(all_in(&desk), all_anew(&desk), "{file} {what}");
    }
}

/// What is still to be deleted while there is something to read is bounded, however many old chats there are; and what is new doesn't wait
/// for it.
#[test]
fn what_is_to_go_never_piles_up_and_nothing_new_waits_for_it() {
    let after_the_last = |count: usize| {
        let mut desk = Desk::new();
        let d = disk(&desk);
        d.folder("/w/site");
        for n in 0..count {
            d.put(format!("/a/projects/one/c{n}.jsonl"), lines(&vec![claude("a"); 1100]));
        }
        desk.there.0.borrow_mut().wall = (1_796_119_200 + 400 * DAY) * 1000;
        knows(&mut desk, &[chats_in(Harness::Claude, "/a")]);
        while indexed(desk.model()).is_none() {
            assert_eq!(steps(&mut desk, 1), 1);
        }
        while indexed(desk.model()).is_some() {
            assert_eq!(steps(&mut desk, 1), 1);
        }
        let left = builds(&mut desk);
        assert_eq!((names(&desk, &Sees::everything()).len(), finds(&desk, &Sees::everything(), "a").len()), (count, 0));
        left
    };
    assert!(after_the_last(12) <= after_the_last(1) + 1);

    // an account goes with far more than that, and there is a new chat: it is there before the other's texts are deleted
    let mut desk = a_world();
    disk(&desk).put(FILES[2], lines(&vec![claude("a"); 5000]));
    builds(&mut desk);
    disk(&desk).put(FILES[0], lines(&[claude("newmarker")]));
    knows(&mut desk, &[chats_in(Harness::Claude, "/a")]);
    while finds(&desk, &Sees::everything(), "newmarker").is_empty() {
        assert_eq!(steps(&mut desk, 1), 1);
    }
    assert!(builds(&mut desk) > 5, "it waited for all that was to go");
}

#[test]
fn an_open_turn_of_a_chat_that_is_too_old_takes_one_place_when_it_ends() {
    let mut desk = a_world();
    desk.there.0.borrow_mut().wall = (1_796_119_200 + 400 * DAY) * 1000;
    let text = lines(&[claude("opening"), claude("last")]);
    let d = disk(&desk);
    for text in [text.trim_end(), &text] {
        d.put(FILES[0], text);
        builds_more(&mut desk);
        // (its title has a place, too)
        assert_eq!(look(&desk, |index| [2, 3].map(|pieces| index.since(&Keeps { since: 0, pieces }).unwrap() > 0)), [true, false]);
    }
    keeps_for(&mut desk, 0);
    builds(&mut desk);
    assert_eq!(finds(&desk, &Sees::everything(), "last").len(), 1);
}

/// What a step has of it can end anywhere, and then the next one begins with what looks like a line.
#[test]
fn the_rest_of_a_line_that_is_too_long_is_none_of_its_own() {
    let mut desk = a_world();
    let long = 512 << 10;
    disk(&desk).put(FILES[0], format!("{}{}{}", "x".repeat(long), lines(&[claude("canary")]), lines(&[claude("next")])));
    builds(&mut desk);
    assert_eq!(["canary", "next"].map(|word| finds(&desk, &Sees::everything(), word).len()), [0, 1]);
    assert_eq!(only(&desk).turns, 1);
}

/// Whoever wants a page of a folder reads all of it for that, so a step asks for one.
#[test]
fn a_step_reads_a_large_folder_once() {
    let mut desk = Desk::new();
    let d = disk(&desk);
    (0..120).for_each(|n| d.put(format!("/a/projects/one/n{n:04}.txt"), "x"));
    knows(&mut desk, &[chats_in(Harness::Claude, "/a")]);
    assert_eq!(steps(&mut desk, 2), 2);
    let before = d.calls();
    assert_eq!(steps(&mut desk, 1), 1);
    // (so many things, and what it takes to open the folder and to have its names)
    assert_eq!(d.calls() - before, ENTRIES + 2);
    d.put("/x/sessions/2026/12/01/more/rollout-2026-12-01T10-00-00-x1.jsonl", Written::more(8, &[0], 0, true));
    knows(&mut desk, &[chats_in(Harness::Codex, "/x")]);
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["x1"], "as deep as in v1");
}

/// So many helpers that nobody goes through them all hide no chat of the user's.
#[test]
fn many_helpers_hide_no_chat() {
    let mut desk = a_world();
    let d = disk(&desk);
    (0..1200).for_each(|n| d.folder(format!("/pi/sessions/--w--/2026-12-01T10_a/{n}")));
    d.put("/pi/sessions/--z--/2026-12-01T10_p1.jsonl", lines(&pi("p1", "/w/site", &["alpha"])));
    builds(&mut desk);
    assert_eq!(names(&desk, &Sees::everything()), ["p1"]);
}
