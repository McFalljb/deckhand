//! What is easily lost between two steps: what the user said yes to, a right that goes, and the ways back.

use deckhand_protocol::{
    command::library::{LedgerKind, LedgerList, LedgerState, MemoryForget, MemoryLock, MemoryMove, MemoryNote, MemoryPin, MemoryUndo, NoteReply},
    error::Detail,
    memory::{NoteRef, NoteRev},
    policy::Act as May,
    text::Line,
};

use super::{
    notes::{told, *},
    *,
};
use crate::{
    engine::testing::for_script,
    ledger::{
        chosen,
        testing::{one, rests, since, undoes},
    },
    limits::{NOTES_OF_ONE_MAX, PINNED_CHARS_MAX},
};

const FACT: &str = "The pool closes in September.";
fn sites(text: &str) -> MemoryNote {
    MemoryNote { owner: Some(of_project(SITE)), ..new(text) }
}
fn everyones(text: &str) -> MemoryNote {
    MemoryNote { owner: Some(for_all()), ..new(text) }
}
fn an_atlas(desk: &mut Desk) -> Someone {
    agent_on(desk, 9, AgentRole::Atlas, None, Level::Free)
}
fn decides(desk: &mut Desk, act: May, decision: Decision) {
    let change = PolicyChange::Act(PolicyAct { role: AgentRole::TabAgent, act, decision });
    desk.does(|cx| drop(PolicySet { change, place: which::Place::Default(which::Yes) }.run(cx).unwrap()));
}

// ---- the user's yes, and rights

/// The question says all that will be saved, as it will stand there, however long it is.
#[test]
fn the_yes_is_for_the_entire_text_that_is_pinned() {
    let long = "𝕏".repeat(1_000);
    for (text, saved) in [("First fact.\rSecond fact.", "First fact. Second fact."), (&long, &long)] {
        let (mut desk, mut window) = a_desk();
        let mut agent = an_agent_there(&mut desk);
        desk.asks(&mut agent, MemoryNote { pin: Some(true), ..new(text) });
        let question = says(&mut desk, &mut window, true);
        told::<MemoryNote>(&mut desk, &mut agent).unwrap().unwrap();
        assert_eq!(texts(&desk), [saved]);
        assert!(question.contains(&format!("“{saved}”")), "{question}");
    }
}
/// Nor does it matter how long the name is of whose it is to be: that is shortened, and the text isn't.
#[test]
fn a_long_folder_takes_nothing_from_the_text() {
    let (mut desk, _) = a_desk();
    let mut atlas = agent_on(&mut desk, 9, AgentRole::Atlas, None, Level::Balanced);
    let (text, folder) = ("𝕏".repeat(1_000), format!("/w/{}last", "ä/".repeat(200)));
    projects(&mut desk, [&*format!("{folder}/in")]);
    let mut window = desk.window();
    desk.asks(&mut atlas, MemoryNote { pin: Some(true), owner: Some(of_folder(&folder)), ..new(&text) });
    let (_, question, _) = desk.question(&mut window).unwrap_or_else(|| panic!("{:?}", told::<MemoryNote>(&mut desk, &mut atlas)));
    assert!(question.contains(&format!("“{text}”")) && question.contains("ä/last"), "{question}");
}
/// Nobody is asked about a text that was forgotten, and a question about one goes as soon as it is.
#[test]
fn nobody_is_asked_about_what_was_forgotten() {
    let (mut desk, mut window) = a_desk();
    let mut agent = an_agent_there(&mut desk);
    let note = does(&mut desk, &mut agent, new(FACT)).unwrap().note;
    let pinned = MemoryNote { pin: Some(true), ..new(&format!("Note: {FACT}")) };
    desk.asks(&mut agent, pinned.clone());
    assert!(desk.question(&mut window).is_some());
    does(&mut desk, &mut window, MemoryForget { note }).unwrap();
    assert!(desk.question(&mut window).is_none());
    assert_eq!(code(does(&mut desk, &mut agent, pinned)), ErrorCode::Forgotten);
    assert!(desk.question(&mut window).is_none());
}
#[test]
fn saving_pinned_does_not_bypass_the_pin_act() {
    for (act, saves) in [(May::CurateNotes, true), (May::WriteNote, false)] {
        let (mut desk, _) = a_desk();
        let mut agent = agent_on(&mut desk, 1, AgentRole::TabAgent, Some(SITE), Level::Free);
        decides(&mut desk, act, Decision::Deny);
        assert_eq!(does(&mut desk, &mut agent, new("Use tabs.")).is_ok(), saves);
        assert_eq!(code(does(&mut desk, &mut agent, MemoryNote { pin: Some(true), ..new("Deploy on Monday.") })), ErrorCode::NotPermitted);
    }
}
/// Off is off for every command, also while the user is asked.
#[test]
fn the_switch_counts_until_the_act_leaves() {
    let (mut desk, mut window) = a_desk();
    let mut atlas = agent_on(&mut desk, 9, AgentRole::Atlas, None, Level::Balanced);
    let NoteReply { note, change, .. } = does(&mut desk, &mut atlas, everyones("Use tabs.")).unwrap();
    desk.asks(&mut atlas, MemoryPin { note: note.clone(), pinned: true });
    assert_eq!(desk.question(&mut window).unwrap().1, "Tell this to every agent at its start: “Use tabs.”");
    does(&mut desk, &mut window, MemorySetEnabled { on: false }).unwrap();
    assert_eq!((desk.question(&mut window), told_any(&mut desk, &mut atlas)), (None, Err(ErrorCode::SwitchedOff)));
    let commands: [Command; 5] = [
        everyones("Deploy on Monday.").into(),
        MemoryForget { note: note.clone() }.into(),
        MemoryMove { note: note.clone(), owner: of_project(SITE) }.into(),
        MemoryPin { note: note.clone(), pinned: true }.into(),
        MemoryUndo { change: change.unwrap() }.into(),
    ];
    for command in commands {
        desk.asks(&mut atlas, command);
        rests(&mut desk);
        assert_eq!(told_any(&mut desk, &mut atlas), Err(ErrorCode::SwitchedOff));
    }
    does(&mut desk, &mut window, MemoryLock { note, locked: true }).unwrap();
}
/// Nobody is asked about a note that isn't there as it was seen, and the question about a move shows the text and to whom it goes.
#[test]
fn a_question_is_about_what_is_there() {
    let (mut desk, mut window) = a_desk();
    let mut atlas = agent_on(&mut desk, 9, AgentRole::Atlas, None, Level::Strict);
    let note = does(&mut desk, &mut window, everyones("Use tabs.")).unwrap().note;
    let moves = MemoryMove { note: note.clone(), owner: of_project(SITE) };
    desk.asks(&mut atlas, moves.clone());
    assert_eq!(desk.question(&mut window).unwrap().1, "Give this note to /w/mono/site: “Use tabs.”");
    does(&mut desk, &mut window, MemoryNote { replace: Some(note.clone()), ..new("Use spaces.") }).unwrap();
    assert_eq!((desk.question(&mut window), told_any(&mut desk, &mut atlas)), (None, Err(ErrorCode::Stale)));
    let commands: [Command; 3] = [moves.into(), MemoryPin { note: note.clone(), pinned: true }.into(), MemoryForget { note }.into()];
    for command in commands {
        desk.asks(&mut atlas, command);
        assert_eq!((desk.question(&mut window), told_any(&mut desk, &mut atlas)), (None, Err(ErrorCode::Stale)));
    }
}

// ---- the ways back

/// No agent undoes what the user did, nor anything from before that, by whichever command. The user undoes all of it.
#[test]
fn a_users_decision_stays_the_users_also_on_the_way_back() {
    let (mut desk, mut window) = a_desk();
    let (mut agent, mut atlas) = (an_agent_there(&mut desk), an_atlas(&mut desk));
    let NoteReply { note, change, .. } = does(&mut desk, &mut agent, new("Use tabs.")).unwrap();
    undoes(&mut desk, &mut window, one(change.unwrap())).unwrap();
    let undo = last_change(&mut desk, &mut window);
    assert_eq!(undoes(&mut desk, &mut atlas, one(undo)).unwrap_err(), ErrorCode::UserOnly);
    assert_eq!(code(does(&mut desk, &mut atlas, MemoryUndo { change: undo })), ErrorCode::UserOnly);
    assert_eq!(texts(&desk).len(), 0);
    undoes(&mut desk, &mut window, one(undo)).unwrap();
    let back = named(&desk, "Use tabs.");
    assert!(back.note == note.note && back != note, "a name is never valid twice");

    // (what comes after that is theirs again, and a user may send the command itself)
    let NoteReply { note, change, .. } = does(&mut desk, &mut atlas, MemoryNote { replace: Some(back), ..new("Use spaces.") }).unwrap();
    does(&mut desk, &mut atlas, MemoryUndo { change: change.unwrap() }).unwrap();
    assert_eq!(texts(&desk), ["Use tabs."]);
    let last = last_change(&mut desk, &mut window);
    does(&mut desk, &mut window, MemoryUndo { change: last }).unwrap();
    assert_eq!((texts(&desk), named(&desk, "Use spaces.") == note), (vec!["Use spaces.".into()], false));
    assert_eq!(code(does(&mut desk, &mut window, MemoryUndo { change: change.unwrap() })), ErrorCode::AlreadyDone);
}
/// What somebody doesn't see any more they don't undo, not what they did themselves either, and they hear of it as of one that isn't there.
#[test]
fn whoever_does_not_see_a_note_any_more_undoes_nothing_of_it() {
    let (mut desk, _) = a_desk();
    let mut agent = agent_on(&mut desk, 1, AgentRole::TabAgent, Some(SITE), Level::Free);
    let change = does(&mut desk, &mut agent, new(FACT)).unwrap().change.unwrap();
    let less = PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::OwnSession });
    desk.does(|cx| drop(PolicySet { change: less, place: which::Place::Default(which::Yes) }.run(cx).unwrap()));
    let none = does(&mut desk, &mut agent, MemoryUndo { change: "chg_99999".parse().unwrap() }).unwrap_err();
    let why = does(&mut desk, &mut agent, MemoryUndo { change }).unwrap_err();
    assert_eq!((why.code(), why.message()), (ErrorCode::NotFound, &*none.message().replace("chg_99999", &change.to_string())));
    assert_eq!(texts(&desk), [FACT]);
}
/// A forgotten text comes back by no older change, also not for the user: only by the undo of that very forgetting.
#[test]
fn undo_of_an_older_replacement_brings_back_nothing_forgotten() {
    let (mut desk, mut window) = a_desk();
    let mut atlas = an_atlas(&mut desk);
    let note = does(&mut desk, &mut atlas, everyones(FACT)).unwrap().note;
    let replaced = does(&mut desk, &mut atlas, MemoryNote { replace: Some(note), ..new("The pool stays open all year.") }).unwrap().change.unwrap();
    let note = does(&mut desk, &mut atlas, MemoryNote { keep_both: Some(true), ..sites(FACT) }).unwrap().note;
    let forgot = does(&mut desk, &mut atlas, MemoryForget { note }).unwrap().change;
    assert_eq!(undoes(&mut desk, &mut atlas, one(replaced)).unwrap_err(), ErrorCode::UserOnly);
    let all = undoes(&mut desk, &mut atlas, since(Wall::at(0))).unwrap();
    assert!(all.undone.is_empty() && all.skipped.len() == 4, "{all:?}");
    assert_eq!(undoes(&mut desk, &mut window, one(replaced)).unwrap_err(), ErrorCode::Forgotten);
    assert_eq!(texts(&desk), ["The pool stays open all year."]);
    // (what came after that is theirs to undo)
    let after = does(&mut desk, &mut atlas, everyones("Use tabs.")).unwrap().change.unwrap();
    undoes(&mut desk, &mut atlas, one(after)).unwrap();
    undoes(&mut desk, &mut window, one(forgot)).unwrap();
    undoes(&mut desk, &mut window, one(replaced)).unwrap();
    assert_eq!(texts(&desk), [FACT, FACT], "everyone's and the site's");
}
/// Whose notes were changed is for the user and Atlas. Everybody else hears of what they did themselves, and of the rest just what they
/// hear of a change that isn't there.
#[test]
fn a_script_cannot_list_changes_of_private_notes() {
    let (mut desk, mut window) = a_desk();
    let (mut script, mut atlas) = (desk.program(for_script()), an_atlas(&mut desk));
    let mut agent = agent_on(&mut desk, 1, AgentRole::TabAgent, Some(SITE), Level::Free);
    let wide =
        [PolicyChange::Control(PolicyControl { role: AgentRole::TabAgent, control: Control::Workspace }), PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::AllLocal })];
    desk.does(|cx| wide.into_iter().for_each(|change| drop(PolicySet { change, place: which::Place::Default(which::Yes) }.run(cx).unwrap())));
    let others = does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(OTHER)), ..new("The other project's fact.") }).unwrap().change.unwrap();
    let own = does(&mut desk, &mut agent, new("Use tabs.")).unwrap().change.unwrap();
    for (who, sees) in [(&mut script, vec![]), (&mut agent, vec![own]), (&mut atlas, vec![own, others]), (&mut window, vec![own, others])] {
        for kind in [None, Some(LedgerKind::Memory)] {
            let listed = does(&mut desk, who, LedgerList { kind, limit: None, after: None }).unwrap().changes;
            assert_eq!(listed.iter().map(|row| row.change).collect::<Vec<_>>(), sees);
        }
        if !sees.contains(&others) {
            let none = undoes(&mut desk, who, one("chg_99999".parse().unwrap())).unwrap_err();
            assert_eq!(undoes(&mut desk, who, one(others)).unwrap_err(), none);
        }
    }
}
/// Who wrote it stays through a lock and a pin and back.
#[test]
fn what_only_marks_a_note_leaves_who_wrote_it() {
    let (mut desk, mut window) = a_desk();
    let mut agent = an_agent_there(&mut desk);
    let NoteReply { note, .. } = does(&mut desk, &mut agent, new("Use tabs.")).unwrap();
    let first = row(&desk, &note.note);
    let locked = does(&mut desk, &mut window, MemoryLock { note: note.clone(), locked: true }).unwrap();
    assert_eq!(code(does(&mut desk, &mut window, MemoryLock { note, locked: false })), ErrorCode::Stale);
    assert_eq!(row(&desk, &locked.note.note), Note { locked: true, version: locked.change.unwrap(), ..first.clone() });
    let unlocked = does(&mut desk, &mut window, MemoryLock { note: locked.note, locked: false }).unwrap().note;
    let pinned = does(&mut desk, &mut window, MemoryPin { note: unlocked, pinned: true }).unwrap().note;
    let last = does(&mut desk, &mut window, MemoryPin { note: pinned, pinned: false }).unwrap();
    assert_eq!(row(&desk, &last.note.note), Note { version: last.change.unwrap(), ..first });
    does(&mut desk, &mut agent, MemoryNote { replace: Some(last.note), ..new("Tabs.") }).unwrap();
}
/// Without room there it stays where it is, and an undo brings it back to where it was.
#[test]
fn a_move_needs_room_there_and_goes_back() {
    let (mut desk, mut window) = a_desk();
    let note = does(&mut desk, &mut window, MemoryNote { pin: Some(true), ..sites("Use tabs.") }).unwrap().note;
    for n in 0..3 {
        let long = format!("{n}{}", "a".repeat(PINNED_CHARS_MAX / 3 - 31));
        does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(OTHER)), pin: Some(true), keep_both: Some(true), ..new(&long) }).unwrap();
    }
    let before = row(&desk, &note.note);
    let moves = |owner| MemoryMove { note: note.clone(), owner };
    assert_eq!(code(does(&mut desk, &mut window, moves(of_project(OTHER)))), ErrorCode::NoRoom);
    assert_eq!(row(&desk, &note.note), before);
    let moved = does(&mut desk, &mut window, moves(of_project(SHOP))).unwrap().change.unwrap();
    assert_eq!(row(&desk, &note.note).owner, Owner::Project(place("/w/mono/shop")));
    undoes(&mut desk, &mut window, one(moved)).unwrap();
    let after = row(&desk, &note.note);
    assert_eq!(after, Note { version: after.version, ..before });
}

// ---- what is said and kept

/// As long as nobody here can read what was forgotten, no note is found, saved or changed.
#[test]
fn unread_fingerprints_do_not_open_a_note() {
    let (mut desk, _) = a_desk();
    let note = plants(&mut desk, "note_ab12", a_note(Owner::Everyone, FACT));
    desk.there.0.borrow_mut().store.insert(("forgotten_notes".into(), "\"chg_1\"".into()), json!({"text": {"of_a_newer_kind": 1}}).to_string());
    desk.restart(Ends::Killed);
    let mut window = desk.window();
    let all = sees(desk.model(), &desk.caller(&window).unwrap(), Route::Asked);
    assert_eq!(super::super::notes(desk.model(), &all).map(drop).unwrap_err().code(), ErrorCode::CoreOutdated);
    let commands: [Command; 4] =
        [MemoryPin { note: note.clone(), pinned: true }.into(), MemoryForget { note: note.clone() }.into(), MemoryMove { note, owner: of_project(SITE) }.into(), everyones("Use tabs.").into()];
    for command in commands {
        desk.asks(&mut window, command);
        rests(&mut desk);
        assert_eq!(told_any(&mut desk, &mut window), Err(ErrorCode::CoreOutdated));
    }
    assert_eq!(texts(&desk), [FACT]);
}
/// A note that a newer core wrote is said to be one, to whoever sees all there are, and stays.
#[test]
fn a_newer_note_stays_as_it_is() {
    let (mut desk, _) = a_desk();
    let newer = (("notes".to_string(), "\"note_ab12\"".to_string()), json!({"text": {"of_a_newer_kind": 1}}).to_string());
    desk.there.0.borrow_mut().store.insert(newer.0.clone(), newer.1.clone());
    desk.restart(Ends::Killed);
    desk.does(tells);
    let (mut window, mut agent) = (desk.window(), an_agent_there(&mut desk));
    let note = NoteRef { note: "note_ab12".parse().unwrap(), rev: NoteRev([0; 4]) };
    for (who, why) in [(&mut window, ErrorCode::CoreOutdated), (&mut agent, ErrorCode::NotFound)] {
        assert_eq!(code(does(&mut desk, who, MemoryForget { note: note.clone() })), why);
        assert_eq!(code(does(&mut desk, who, MemoryNote { replace: Some(note.clone()), ..new("Use tabs.") })), why);
    }
    assert_eq!(desk.tries(|cx| brings_note(cx, &note.note, a_note(Owner::Everyone, FACT))), Ok(false));
    does(&mut desk, &mut window, everyones("Use tabs.")).unwrap();
    assert_eq!(desk.there.0.borrow().store[&newer.0], newer.1);
}
/// The answer names the notes that say the same to some of the same agents, as far as the asker sees them. They stay.
#[test]
fn whoever_forgets_hears_where_the_same_still_stands() {
    let (mut desk, mut window) = a_desk();
    let mut agent = an_agent_there(&mut desk);
    let both = |note| MemoryNote { keep_both: Some(true), ..note };
    let everyones = does(&mut desk, &mut window, everyones(FACT)).unwrap().note;
    let folders = does(&mut desk, &mut window, both(MemoryNote { owner: Some(of_folder("/w")), ..new(FACT) })).unwrap().note;
    does(&mut desk, &mut window, both(MemoryNote { owner: Some(of_project(OTHER)), ..new(FACT) })).unwrap();
    let mine = does(&mut desk, &mut agent, both(new(FACT))).unwrap().note;
    let answer = does(&mut desk, &mut agent, MemoryForget { note: mine }).unwrap();
    let also = answer.also.unwrap();
    assert!(also.len() == 2 && [&everyones, &folders].iter().all(|note| also.contains(note)), "{also:?}");
    assert_eq!(texts(&desk).len(), 3);
    let answer = does(&mut desk, &mut window, MemoryForget { note: everyones }).unwrap();
    assert_eq!(answer.also.map(|all| all.len()), Some(2), "the folder's, and the other project's");
    let answer = does(&mut desk, &mut window, MemoryForget { note: folders }).unwrap();
    assert_eq!(answer.also, None);
}
/// A chat that the note names is told only to whoever sees that chat.
#[test]
fn a_reference_is_not_permission_to_see_a_chat() {
    let theirs = |name: &str, sign_in: Option<SignIn>| From { conversation: conversation(name), sign_in, owner: Owner::Project(place("/w/mono/site")) };
    for (is_user, names) in [(false, &["mine", "codex", "again"][..]), (true, &["mine", "codex", "again", "private", "nobody_knows"])] {
        let (mut desk, mut window) = a_desk();
        let mut agent = an_agent_there(&mut desk);
        let own = sign_in("claude", Some("/acc/own"));
        let (codex, private) = (sign_in("codex", Some("/acc/codex")), sign_in("claude", Some("/acc/chosen")));
        let chats = vec![theirs("mine", Some(own.clone())), theirs("codex", Some(codex)), theirs("again", Some(own)), theirs("private", Some(private)), theirs("nobody_knows", None)];
        let note = plants(&mut desk, "note_ab12", Note { chats, ..a_note(Owner::Project(place("/w/mono/site")), "Use tabs.") });
        let answer = does(&mut desk, if is_user { &mut window } else { &mut agent }, MemoryForget { note }).unwrap();
        assert_eq!(answer.still_in, Some(names.iter().copied().map(conversation).collect()));
    }
}
/// What came in before a check was there is looked at as a whole before others find it.
#[test]
fn moving_a_note_scans_its_error() {
    let (mut desk, _) = a_desk();
    let mut atlas = an_atlas(&mut desk);
    let secret = concat!("pass", "word=hunter2hunter2").to_string();
    let note = plants(&mut desk, "note_ab12", Note { error: Some(secret), ..a_note(Owner::Project(place("/w/mono/site")), "Fix auth.") });
    assert_eq!(code(does(&mut desk, &mut atlas, MemoryMove { note: note.clone(), owner: for_all() })), ErrorCode::HoldsSecret);
    assert_eq!(named(&desk, "Fix auth."), note);
}
/// Of the chats that wrote a note the newest four are named.
#[test]
fn a_note_names_the_newest_chats() {
    let (mut desk, _) = a_desk();
    let mut agent = an_agent_there(&mut desk);
    let mut note = does(&mut desk, &mut agent, new("0")).unwrap().note;
    for n in 1..6 {
        desk.does(|cx| works_as(cx, AgentId::here(1), Some(RunsAs { sign_in: sign_in("claude", Some("/acc/own")), conversation: Some(conversation(&format!("c{n}"))) })));
        note = does(&mut desk, &mut agent, MemoryNote { replace: Some(note), ..new(&n.to_string()) }).unwrap().note;
    }
    let chats: Vec<_> = row(&desk, &note.note).chats.into_iter().map(|it| it.conversation).collect();
    assert_eq!(chats, ["c2", "c3", "c4", "c5"].map(conversation));
}
/// What somebody is told to do next, they may do.
#[test]
fn a_refusal_sends_nobody_to_another_one() {
    let (mut desk, mut window) = a_desk();
    let mut nowhere = agent_on(&mut desk, 4, AgentRole::TabAgent, None, Level::Balanced);
    let mut atlas = an_atlas(&mut desk);
    let why = does(&mut desk, &mut nowhere, new("Use tabs.")).unwrap_err();
    assert!(why.code() == ErrorCode::UserOnly && !why.message().contains("Say for whom"), "{why}");
    let why = does(&mut desk, &mut atlas, new("Use tabs.")).unwrap_err();
    assert!(why.code() == ErrorCode::BadArguments && why.message().contains("Say for whom"), "{why}");
    let why = does(&mut desk, &mut window, MemoryNote { error: Some("x".repeat(1_001).parse().unwrap()), ..everyones("Use tabs.") }).unwrap_err();
    assert!(why.code() == ErrorCode::TooLarge && !why.message().contains("a note has"), "{why}");
    for empty in ["", " \n"] {
        assert_eq!(code(does(&mut desk, &mut window, MemoryNote { error: Some(empty.parse().unwrap()), ..everyones("Use tabs.") })), ErrorCode::BadArguments);
    }
}

// ---- one path for every undo

/// What somebody else did isn't theirs to undo, and by its number they hear of it as of one that isn't there: also if nothing is left of
/// the note.
#[test]
fn a_change_that_is_not_mine_is_not_mine_to_undo_by_number() {
    let (mut desk, mut window) = a_desk();
    let mut on = |n, at| agent_on(&mut desk, n, AgentRole::TabAgent, Some(at), Level::Free);
    let (mut one, mut other, mut away) = (on(1, SITE), on(2, SITE), on(3, OTHER));
    let NoteReply { note, change, .. } = does(&mut desk, &mut one, new(FACT)).unwrap();
    let change = change.unwrap();
    let none = does(&mut desk, &mut other, MemoryUndo { change: "chg_99999".parse().unwrap() }).unwrap_err();
    let is_none = |desk: &mut Desk, who: &mut Someone| {
        let why = does(desk, who, MemoryUndo { change }).unwrap_err();
        assert_eq!((why.code(), why.message()), (ErrorCode::NotFound, &*none.message().replace("chg_99999", &change.to_string())));
    };
    is_none(&mut desk, &mut other);
    assert_eq!(texts(&desk), [FACT]);
    does(&mut desk, &mut window, MemoryForget { note }).unwrap();
    is_none(&mut desk, &mut away);
    // (their own is there for them, and is told as what it is)
    assert_eq!(code(does(&mut desk, &mut one, MemoryUndo { change })), ErrorCode::Stale);
}
/// A change that is none of a note's isn't there for this command, however it stands with it.
#[test]
fn what_is_no_change_of_a_note_is_told_as_none() {
    let (mut desk, _) = a_desk();
    let mut agent = agent_on(&mut desk, 1, AgentRole::TabAgent, Some(SITE), Level::Free);
    let mut changes = vec![];
    for _ in 0..2 {
        desk.does(|cx| changes.push(chosen(cx, LedgerKind::Prompt, Line::cleaned("chosen"), Line::cleaned("x"), None, |change| MemoryUndo { change }.into())));
    }
    let none = does(&mut desk, &mut agent, MemoryUndo { change: "chg_99999".parse().unwrap() }).unwrap_err();
    for change in changes {
        let why = does(&mut desk, &mut agent, MemoryUndo { change }).unwrap_err();
        assert_eq!((why.code(), why.message()), (ErrorCode::NotFound, &*none.message().replace("chg_99999", &change.to_string())));
    }
}
/// The command by itself is an undo as the ledger's is: the change is undone then, the one before it can go back, and there is no other list.
#[test]
fn an_undo_by_the_command_itself_is_one_in_the_ledger() {
    let (mut desk, mut window) = a_desk();
    let mut agent = agent_on(&mut desk, 1, AgentRole::TabAgent, Some(SITE), Level::Free);
    let first = does(&mut desk, &mut agent, new("v1")).unwrap();
    let second = does(&mut desk, &mut agent, MemoryNote { replace: Some(first.note), ..new("v2") }).unwrap().change.unwrap();
    does(&mut desk, &mut agent, MemoryUndo { change: second }).unwrap();
    assert_eq!(texts(&desk), ["v1"]);
    let listed = does(&mut desk, &mut window, LedgerList { kind: None, limit: None, after: None }).unwrap().changes;
    assert_eq!(listed.iter().map(|row| row.state).collect::<Vec<_>>(), [LedgerState::Active, LedgerState::Reverted, LedgerState::Active]);
    assert_eq!(code(does(&mut desk, &mut agent, MemoryUndo { change: second })), ErrorCode::AlreadyDone);
    does(&mut desk, &mut agent, MemoryUndo { change: first.change.unwrap() }).unwrap();
    assert_eq!(texts(&desk), Vec::<String>::new());
}
/// What the user may only at this window, they may only there by whatever way: a pin with a new note, a pin that is taken off with a new
/// text, and an undo. The refusal says where. A browser saves and replaces, and a pin stays then.
#[test]
fn a_browser_neither_pins_nor_undoes() {
    let (mut desk, mut window) = a_desk();
    let mut browser = desk.browser();
    let not_there = |answer: Result<NoteReply, Refusal>| {
        let why = answer.unwrap_err();
        assert!(why.code() == ErrorCode::UserOnly && why.message().contains("window"), "{why}");
    };
    not_there(does(&mut desk, &mut browser, MemoryNote { pin: Some(true), ..everyones("From a browser.") }));
    let note = does(&mut desk, &mut window, everyones(FACT)).unwrap().note;
    let forgot = does(&mut desk, &mut window, MemoryForget { note }).unwrap().change;
    let why = does(&mut desk, &mut browser, MemoryUndo { change: forgot }).unwrap_err();
    assert!(why.code() == ErrorCode::UserOnly && why.message().contains("window"), "{why}");
    assert_eq!((undoes(&mut desk, &mut browser, one(forgot)), texts(&desk)), (Err(ErrorCode::UserOnly), vec![]));

    let pinned = does(&mut desk, &mut window, MemoryNote { pin: Some(true), ..sites("Use tabs.") }).unwrap().note;
    not_there(does(&mut desk, &mut browser, MemoryNote { replace: Some(pinned.clone()), pin: Some(false), ..new("Use spaces.") }));
    let still = does(&mut desk, &mut browser, MemoryNote { replace: Some(pinned), ..new("Use spaces.") }).unwrap().note;
    assert!(row(&desk, &still.note).pinned);
}
/// To take a pin off is to change it, also with a new text: whoever may not do the one can't do the other, and who is asked for the one is
/// asked for the other.
#[test]
fn whoever_replaces_a_note_takes_its_pin_off_only_if_they_may_pin() {
    let (mut desk, mut window) = a_desk();
    let pinned = does(&mut desk, &mut window, MemoryNote { pin: Some(true), ..sites("Use tabs.") }).unwrap().note;
    let mut agent = agent_on(&mut desk, 1, AgentRole::TabAgent, Some(SITE), Level::Balanced);
    let unpins = MemoryNote { replace: Some(pinned), pin: Some(false), ..new("Use spaces.") };
    desk.asks(&mut agent, unpins.clone());
    let (_, question, _) = desk.question(&mut window).expect("they are asked");
    assert!(question.contains("unpinned") && question.contains("“Use spaces.”"), "{question}");
    decides(&mut desk, May::CurateNotes, Decision::Deny);
    assert_eq!((desk.question(&mut window), told_any(&mut desk, &mut agent)), (None, Err(ErrorCode::NotPermitted)));
    let _ = agent_on(&mut desk, 1, AgentRole::TabAgent, Some(SITE), Level::Free);
    decides(&mut desk, May::CurateNotes, Decision::Deny);
    assert_eq!(code(does(&mut desk, &mut agent, unpins)), ErrorCode::NotPermitted);
    assert_eq!(texts(&desk), ["Use tabs."]);
}
/// Whoever is asked for their memory hears nothing of a pin: to say that there is to be none is the same with every note, there or not. And
/// the user's yes takes none off for somebody who may not.
#[test]
fn memory_on_ask_says_nothing_of_a_pin() {
    let (mut desk, mut window) = a_desk();
    let mut agent = agent_on(&mut desk, 1, AgentRole::TabAgent, Some(SITE), Level::Free);
    let pinned = does(&mut desk, &mut window, MemoryNote { pin: Some(true), ..sites("Use tabs.") }).unwrap().note;
    let plain = does(&mut desk, &mut window, sites(FACT)).unwrap().note;
    let all = [pinned.clone(), plain, NoteRef { rev: NoteRev([0; 4]), ..pinned.clone() }, NoteRef { note: "note_ab12".parse().unwrap(), rev: NoteRev([0; 4]) }];
    let unpins = |note: &NoteRef| MemoryNote { replace: Some(note.clone()), pin: Some(false), ..new("Use spaces.") };
    let ask = PolicyChange::Capability(PolicyCapability { role: AgentRole::TabAgent, capability: Capability::Memory, decision: Decision::Ask });
    desk.does(|cx| drop(PolicySet { change: ask, place: which::Place::Default(which::Yes) }.run(cx).unwrap()));
    for note in &all {
        decides(&mut desk, May::CurateNotes, Decision::Allow);
        desk.asks(&mut agent, unpins(note));
        let heard = desk.heard(&mut agent);
        assert!(heard.iter().all(|heard| matches!(heard, Pending | Asks(..))) && desk.question(&mut window).is_some(), "{note}: {heard:?}");
        // (they may not any more, and so there is nothing left to agree to)
        decides(&mut desk, May::CurateNotes, Decision::Deny);
        assert_eq!((desk.question(&mut window), told_any(&mut desk, &mut agent)), (None, Err(ErrorCode::NotPermitted)), "{note}");
        desk.asks(&mut agent, unpins(note));
        assert_eq!((desk.question(&mut window), told_any(&mut desk, &mut agent)), (None, Err(ErrorCode::NotPermitted)), "{note}");
    }
    assert_eq!(named(&desk, "Use tabs."), pinned);
    decides(&mut desk, May::CurateNotes, Decision::Allow);
    desk.asks(&mut agent, unpins(&pinned));
    says(&mut desk, &mut window, true);
    assert!(told_any(&mut desk, &mut agent).is_ok() && !row(&desk, &pinned.note).pinned);
}

// ---- a project goes elsewhere

/// Two projects change places. Each one's notes stay its own, and so does what each has forgotten.
#[test]
fn swapping_two_projects_keeps_each_ones_notes_and_forgotten_apart() {
    let (mut desk, mut window) = a_desk();
    does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(API)), ..new("Use tabs.") }).unwrap();
    let other = does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(OTHER)), ..new("Use tabs.") }).unwrap().note;
    does(&mut desk, &mut window, MemoryForget { note: other }).unwrap();
    for (from, to) in [("/srv/api", "/srv/swap"), ("/srv/other", "/srv/api"), ("/srv/swap", "/srv/other")] {
        files(&desk).rename(from, to);
    }
    looks_again(&mut desk);
    assert_eq!(found(&desk), [(Owner::Project(place("/srv/other")), "Use tabs.".into())]);
    assert_eq!(code(does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(OTHER)), ..new("Use tabs.") })), ErrorCode::Forgotten);
}
/// A project comes to where notes are already. What it has forgotten isn't said there any more, and what both say is there once.
#[test]
fn what_a_project_has_forgotten_is_forgotten_where_it_goes() {
    let (mut desk, mut window) = a_desk();
    for text in ["Use tabs.", FACT] {
        plants(&mut desk, &format!("note_{}", text.len()), a_note(Owner::Project(place("/srv/else")), text));
        let note = does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(OTHER)), ..new(text) }).unwrap().note;
        if text != FACT {
            does(&mut desk, &mut window, MemoryForget { note }).unwrap();
        }
    }
    other_goes(&mut desk);
    assert_eq!(found(&desk), [(Owner::Project(place("/srv/else")), FACT.into())]);
}
/// Of two that say the same the one stays that was there, with its pin and its lock: also if a chat that it came from moved, and whatever the
/// two are called.
#[test]
fn a_note_that_was_there_stays_though_its_chat_moved() {
    for (there, comes) in [("note_aaa", "note_zzz"), ("note_zzz", "note_aaa")] {
        let (mut desk, _) = a_desk();
        let [from, to] = ["/srv/other", "/srv/else"].map(|at| Owner::Project(place(at)));
        let chats = vec![From { conversation: conversation("theirs"), sign_in: None, owner: from.clone() }];
        plants(&mut desk, there, Note { chats, pinned: true, locked: true, ..a_note(to, "Use tabs.") });
        plants(&mut desk, comes, a_note(from, "Use tabs."));
        other_goes(&mut desk);
        assert_eq!(rows(&desk).map(|(id, note)| (id.to_string(), note.pinned, note.locked)).collect::<Vec<_>>(), [(there.into(), true, true)]);
    }
}
/// A note went when its project came to where the same is said, or was forgotten. An undo that would take it away says that it isn't there, and
/// leaves what is; one of everything does the others.
#[test]
fn an_undo_takes_nothing_away_that_is_gone() {
    for (restored, is_forgotten_there) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut desk, mut window) = a_desk();
        let theirs = plants(&mut desk, "note_ab12", a_note(Owner::Project(place("/srv/else")), "Use tabs."));
        if is_forgotten_there {
            does(&mut desk, &mut window, MemoryForget { note: theirs }).unwrap();
        }
        let NoteReply { note, change, .. } = does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(OTHER)), ..new("Use tabs.") }).unwrap();
        let mut undo = change.unwrap();
        let mut began = Wall::at(0);
        if restored {
            let forgot = does(&mut desk, &mut window, MemoryForget { note }).unwrap().change;
            desk.later(Duration::from_secs(1));
            began = Wall::at(desk.there.0.borrow().now as i64 + desk.there.0.borrow().wall);
            does(&mut desk, &mut window, MemoryUndo { change: forgot }).unwrap();
            undo = last_change(&mut desk, &mut window);
        }
        let another = does(&mut desk, &mut window, everyones(FACT)).unwrap().change.unwrap();
        other_goes(&mut desk);
        let (before, last) = (found(&desk), last_change(&mut desk, &mut window));
        assert_eq!(before.len(), if is_forgotten_there { 1 } else { 2 });
        assert_eq!(code(does(&mut desk, &mut window, MemoryUndo { change: undo })), ErrorCode::Gone);
        assert_eq!(undoes(&mut desk, &mut window, one(undo)).unwrap_err(), ErrorCode::Gone);
        assert_eq!((found(&desk), last_change(&mut desk, &mut window)), (before, last), "nothing was done");
        let all = undoes(&mut desk, &mut window, since(began)).unwrap();
        assert!(all.undone.contains(&another) && !all.undone.contains(&undo), "{all:?}");
        assert!(all.skipped.iter().any(|it| it.as_str().starts_with(&format!("{undo}: "))), "{all:?}");
    }
}
/// A name says all that a note is: also whose the chats are that it came from.
#[test]
fn a_notes_version_follows_a_source_that_moves_without_the_note() {
    let (mut desk, mut window) = a_desk();
    let mut agent = agent_on(&mut desk, 2, AgentRole::TabAgent, Some(OTHER), Level::Free);
    let note = does(&mut desk, &mut agent, new(FACT)).unwrap().note;
    let shared = does(&mut desk, &mut window, MemoryMove { note, owner: for_all() }).unwrap().note;
    let before = row(&desk, &shared.note);
    other_goes(&mut desk);
    let after = row(&desk, &shared.note);
    assert_eq!((&after.owner, &after.chats[0].owner), (&Owner::Everyone, &Owner::Project(place("/srv/else"))));
    assert!(after.version != before.version && after.name(&shared.note) != shared);
}
/// Under one id two accounts have different chats, and a note can come from both.
#[test]
fn another_accounts_chat_of_the_same_name_is_not_the_same_source() {
    let (mut desk, _) = a_desk();
    let mut one = an_agent_there(&mut desk);
    let mut other = agent_on(&mut desk, 2, AgentRole::TabAgent, Some(SITE), Level::Balanced);
    desk.does(|cx| works_as(cx, AgentId::here(2), Some(RunsAs { sign_in: sign_in("claude", Some("/acc/chosen")), conversation: Some(conversation("mine")) })));
    let first = does(&mut desk, &mut one, new(FACT)).unwrap().note;
    let note = does(&mut desk, &mut other, MemoryNote { replace: Some(first), ..new("The pool closes in October.") }).unwrap().note;
    let note = does(&mut desk, &mut other, MemoryNote { replace: Some(note), ..new("The pool closes in May.") }).unwrap().note;
    assert_eq!(row(&desk, &note.note).chats.len(), 2, "each once");
    assert_eq!(does(&mut desk, &mut one, MemoryForget { note }).unwrap().still_in, Some(vec![conversation("mine")]));
}

// ---- nobody hears more than they may

/// With *Memory* on *ask* nobody is told anything of a note, or of what was forgotten, before the user has agreed. Then they are.
#[test]
fn memory_on_ask_says_nothing_before_the_user_agrees() {
    let (mut desk, mut window) = a_desk();
    let mut atlas = an_atlas(&mut desk);
    let note = does(&mut desk, &mut window, sites("Secret roadmap.")).unwrap().note;
    let forgotten = does(&mut desk, &mut window, sites(FACT)).unwrap().note;
    does(&mut desk, &mut window, MemoryForget { note: forgotten }).unwrap();
    let ask = PolicyChange::Capability(PolicyCapability { role: AgentRole::Atlas, capability: Capability::Memory, decision: Decision::Ask });
    desk.does(|cx| drop(PolicySet { change: ask, place: which::Place::Default(which::Yes) }.run(cx).unwrap()));
    let stale = NoteRef { rev: NoteRev([0; 4]), ..note.clone() };
    let commands: [(Command, ErrorCode); 6] = [
        (MemoryForget { note: stale.clone() }.into(), ErrorCode::Stale),
        (MemoryPin { note: stale.clone(), pinned: true }.into(), ErrorCode::Stale),
        (MemoryMove { note: stale.clone(), owner: for_all() }.into(), ErrorCode::Stale),
        (MemoryNote { replace: Some(stale), ..new("Another one.") }.into(), ErrorCode::Stale),
        (sites(FACT).into(), ErrorCode::Forgotten),
        (MemoryUndo { change: "chg_99999".parse().unwrap() }.into(), ErrorCode::NotFound),
    ];
    for (command, why) in commands {
        let name = command.name();
        desk.asks(&mut atlas, command);
        let heard = desk.heard(&mut atlas);
        assert!(heard.iter().all(|heard| matches!(heard, Pending | Asks(..))), "{name}: they hear something before the user agrees: {heard:?}");
        let question = says(&mut desk, &mut window, true);
        assert!(!question.is_empty(), "{name}");
        assert_eq!(told_any(&mut desk, &mut atlas), Err(why), "{name}");
    }
    desk.asks(&mut atlas, MemoryForget { note });
    says(&mut desk, &mut window, true);
    assert_eq!((told_any(&mut desk, &mut atlas), texts(&desk).len()), (Ok(()), 0));
}
/// Whoever may only write for their own project hears the same of every other one, whether it is there or not.
#[test]
fn whoever_may_not_write_elsewhere_learns_nothing_of_what_is_there() {
    let (mut desk, _) = a_desk();
    let mut agent = an_agent_there(&mut desk);
    let mut why = |owner| does(&mut desk, &mut agent, MemoryNote { owner: Some(owner), ..new("x") }).unwrap_err();
    let is = why(of_project(OTHER));
    assert_eq!(is.code(), ErrorCode::UserOnly);
    for owner in [of_project(999), of_folder("/srv"), of_folder("/srv/nope"), of_folder("/w"), for_all()] {
        assert_eq!(why(owner.clone()), is, "{owner:?}");
    }
    does(&mut desk, &mut agent, sites("Their own.")).unwrap();
}
/// With *Agent memory* off no agent hears of a change of a note, not of their own either. The user does.
#[test]
fn with_memory_off_no_agent_hears_of_changes_of_notes() {
    let (mut desk, mut window) = a_desk();
    let mut atlas = an_atlas(&mut desk);
    let change = does(&mut desk, &mut atlas, sites("Use tabs.")).unwrap().change.unwrap();
    let listed = |desk: &mut Desk, who: &mut Someone| does(desk, who, LedgerList { kind: Some(LedgerKind::Memory), limit: None, after: None }).unwrap().changes.len();
    for on in [true, false, true] {
        does(&mut desk, &mut window, MemorySetEnabled { on }).unwrap();
        if on {
            desk.restart(Ends::Killed);
            desk.does(tells);
            (window, atlas) = (desk.window(), an_atlas(&mut desk));
        }
        assert_eq!((listed(&mut desk, &mut atlas), listed(&mut desk, &mut window)), (usize::from(on), 1));
        if !on {
            assert_eq!(undoes(&mut desk, &mut atlas, one(change)).unwrap_err(), ErrorCode::NotFound);
        }
    }
}
/// What a folder is called is somebody else's text: in a question it is on one line, reads from left to right, and tells no secret.
#[test]
fn a_folders_name_says_nothing_else_in_a_question() {
    let (mut desk, _) = a_desk();
    let mut atlas = agent_on(&mut desk, 9, AgentRole::Atlas, None, Level::Balanced);
    let folder = concat!("/w/a\nb\u{202e}” pass", "word=hunter2hunter2");
    projects(&mut desk, [&*format!("{folder}/in")]);
    let mut window = desk.window();
    desk.asks(&mut atlas, MemoryNote { pin: Some(true), owner: Some(of_folder(folder)), ..new("Use tabs.") });
    let (_, question, _) = desk.question(&mut window).unwrap_or_else(|| panic!("{:?}", told::<MemoryNote>(&mut desk, &mut atlas)));
    assert!(!question.contains("hunter2") && !question.contains(['\n', '\u{202e}']) && question.matches(['“', '”']).count() == 2, "{question:?}");
}

// ---- how much

/// Whoever has no room for a pin hears how much there is, how much it would be, and how much there may be.
#[test]
fn a_move_without_room_says_how_much_there_is_and_would_be() {
    let (mut desk, mut window) = a_desk();
    let note = does(&mut desk, &mut window, MemoryNote { pin: Some(true), ..sites("Use tabs.") }).unwrap().note;
    for letter in ["a", "b", "c"] {
        does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(OTHER)), pin: Some(true), keep_both: Some(true), ..new(&letter.repeat(836)) }).unwrap();
    }
    let before = found(&desk);
    let why = does(&mut desk, &mut window, MemoryMove { note, owner: of_project(OTHER) }).unwrap_err();
    let Some(Detail::Room(room)) = why.detail() else { panic!("{why:?}") };
    assert_eq!((why.code(), [room.used, room.would_be, room.limit].map(|it| it.get())), (ErrorCode::NoRoom, [2_598, 2_637, 2_600]));
    assert_eq!(found(&desk), before);
}
/// Nobody gets at their start what is nobody's: so a pin there takes no room, neither theirs nor everyone's.
#[test]
fn a_pin_of_nobodys_takes_no_room() {
    let (mut desk, mut window) = a_desk();
    for n in 0..4 {
        let note = Note { pinned: true, ..a_note(Owner::Unknown, &format!("{n}{}", "a".repeat(900))) };
        assert_eq!(desk.tries(|cx| brings_note(cx, &format!("note_a{n}").parse().unwrap(), note)), Ok(true));
    }
    does(&mut desk, &mut window, MemoryNote { pin: Some(true), ..everyones("Use tabs.") }).unwrap();
}
/// A lock takes no room: with not one note and not one pinned character more to spare, one is locked and unlocked.
#[test]
fn a_lock_takes_no_room() {
    let (mut desk, mut window) = a_desk();
    let id = |n: usize| NoteId::named(&format!("x{n}")).unwrap();
    desk.does(|cx| (0..NOTES_OF_ONE_MAX - 3).for_each(|n| drop(cx.model[Memory].notes.insert(id(n), a_note(Owner::Everyone, &format!("Fact {n}"))))));
    let mut note = None;
    for letter in ["a", "b", "c"] {
        let long = letter.repeat(PINNED_CHARS_MAX / 3 - 30);
        note = Some(does(&mut desk, &mut window, MemoryNote { pin: Some(true), keep_both: Some(true), ..everyones(&long) }).unwrap().note);
    }
    assert_eq!(code(does(&mut desk, &mut window, MemoryNote { keep_both: Some(true), ..everyones("One more.") })), ErrorCode::NoRoom);
    let locked = does(&mut desk, &mut window, MemoryLock { note: note.unwrap(), locked: true }).unwrap().note;
    does(&mut desk, &mut window, MemoryLock { note: locked, locked: false }).unwrap();
}
