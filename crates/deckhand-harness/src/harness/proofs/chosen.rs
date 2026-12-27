//! What the user chose for a harness, by the commands with which they do: what a start gets of it, who hears of it, and what an undo does.

use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        Command, CommandArgs,
        agents::{AccountSetting, AgentConfigure, AgentConfigureReset, FallbackSetting, FlagsSetting, HarnessSetting, ModelSetting, SkipPermissionsSetting, UseSetting},
        desk::{ConfirmAccept, PolicySet},
        library::{LedgerUndo, UndoChange, UndoReply, UndoWhat},
    },
    message::{CoreMessage, Finally, Finished, ResultMessage, Said as Told},
    policy::{Act, Control, Decision, Level, PolicyAct, PolicyChange, PolicyControl, PolicyReach},
    text::HarnessId,
    view::HarnessChoice,
    which::{Place as At, Yes},
};

use super::*;
use crate::engine::{
    self,
    testing::{Heard, Someone},
};

pub fn here() -> At {
    At::Project(ProjectId::here(1))
}
pub const EVERYWHERE: At = At::Default(Yes);

/// What a command came to once every worker is through.
pub fn does<C: CommandArgs + Into<Command>>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
    desk.hears(who);
    desk.asks(who, command);
    login::goes_on(desk);
    let said = desk.hears(who);
    let mut answers = said.iter().filter_map(|message| match message {
        CoreMessage::Result(ResultMessage { result: Told::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer.clone()),
        _ => None,
    });
    let (Some(answer), None) = (answers.next(), answers.next()) else { panic!("no answer, or two: {said:?}") };
    answer.read::<C>()
}
/// A core that has a project in which all the wishes here are, and the window of whoever sits there.
pub fn a_project() -> (Desk, Someone) {
    let mut desk = desk();
    assert_eq!(workspace::testing::projects(&mut desk, ["/w/site"]), [ProjectId::here(1)]);
    let window = desk.window();
    (desk, window)
}
pub fn flags(line: &str) -> HarnessSetting {
    HarnessSetting::Flags(FlagsSetting { flags: Some(super::line(line)) })
}
pub fn model(name: &str) -> HarnessSetting {
    HarnessSetting::Model(ModelSetting { model: Some(line(name)), thinking: None })
}
pub fn account(name: Option<&str>) -> HarnessSetting {
    HarnessSetting::Account(AccountSetting { account: name.map(|name| name.parse().unwrap()) })
}
fn never_asks(on: Option<bool>) -> HarnessSetting {
    HarnessSetting::SkipPermissions(SkipPermissionsSetting { on })
}
pub fn sets(harness: &str, place: At, set: HarnessSetting) -> AgentConfigure {
    AgentConfigure { harness: harness.parse().unwrap(), set, place }
}
pub fn chooses(desk: &mut Desk, who: &mut Someone, place: At, set: HarnessSetting) -> ChangeId {
    desk.hears(who);
    desk.asks(who, sets("scripted", place, set));
    match desk.answer(who) {
        // (it makes them ask less)
        Heard::Asks(ask, _, Some(token)) => {
            desk.asks(who, ConfirmAccept { ask, token });
            let done = desk.hears(who).into_iter().find_map(|message| if let CoreMessage::Finished(Finished { answer, .. }) = message { Some(answer) } else { None });
            done.expect("they agreed").read::<AgentConfigure>().unwrap().change.unwrap()
        }
        Heard::Done => *desk.model()[Harnesses].replaced.iter().map(|(id, _)| id).max().unwrap(),
        other => panic!("{other:?}"),
    }
}
fn undoes(desk: &mut Desk, who: &mut Someone, change: ChangeId) -> Result<UndoReply, Refusal> {
    does(desk, who, LedgerUndo { what: UndoWhat::Change(UndoChange { change }) })
}
/// What was chosen, as whoever sits there sees it.
fn choice(desk: &Desk, who: &Caller, project: Option<u64>) -> Option<HarnessChoice> {
    shown(desk, who).choices.into_iter().find(|it| it.harness.as_str() == "scripted" && it.project == project.map(ProjectId::here))
}
fn shown(desk: &Desk, who: &Caller) -> SettingsView {
    let see = See { model: desk.model(), who, client: None };
    let mut view = crate::settings::settings(&see);
    in_settings(&see, &mut view);
    view
}
fn args(desk: &Desk) -> String {
    last(desk).argv.join(" ")
}
/// Each way in which somebody starts a new one, and whether that is the user by hand.
fn starters() -> [(&'static str, StartedBy, bool); 4] {
    let user = |role| StartedBy::User { role, asked: None };
    let by_agent = StartedBy::Agent { agent: agent(1), place: Reach::SameProject, beside: false, for_job: false, asked: None };
    [("by hand", user(AgentRole::TabAgent), true), ("a script", user(AgentRole::TabAgent), false), ("a job", user(AgentRole::Job), false), ("an agent", by_agent, false)]
}
/// Somebody starts one, and it ends. What its program was told, without what is always so.
fn started(desk: &mut Desk, by: &StartedBy, by_hand: bool, n: u64) -> String {
    let child = runs(desk, &Wish { by: by.clone(), by_hand, ..wish(n, Talk::New) });
    let args = args(desk);
    ends(desk, child);
    args.split_once("--new ").map(|(_, rest)| rest.split_once(' ').map_or("", |(_, rest)| rest).to_string()).unwrap()
}

/// The project's choice takes the place of the one for everywhere, and what is only for the user doesn't reach whoever else starts one.
#[test]
fn a_start_gets_what_was_chosen_for_it_and_nothing_that_is_only_the_users() {
    let (mut desk, mut window) = a_project();
    runs(&mut desk, &wish(1, Talk::New));
    let mut n = 10;
    let mut all = |desk: &mut Desk| {
        starters().map(|(_, by, by_hand)| {
            n += 1;
            started(desk, &by, by_hand, n)
        })
    };
    assert_eq!(all(&mut desk), ["", "", "", ""]);
    chooses(&mut desk, &mut window, EVERYWHERE, model("large"));
    chooses(&mut desk, &mut window, EVERYWHERE, flags("--fast --theme dark --unknown x"));
    assert_eq!(all(&mut desk), ["--model large --fast --theme dark --unknown x", "", "", ""], "not even a safe one");
    // (each kind by itself)
    chooses(&mut desk, &mut window, here(), model("small"));
    assert_eq!(all(&mut desk), ["--model small --fast --theme dark --unknown x", "--model small", "--model small", "--model small"]);
    chooses(&mut desk, &mut window, here(), flags("--fast --theme light --ask-nothing"));
    assert_eq!(all(&mut desk), ["--model small --fast --theme light --ask-nothing", "--model small --fast", "--model small --fast", "--model small --fast"]);
    // None at all is a choice, too.
    chooses(&mut desk, &mut window, here(), flags(" "));
    chooses(&mut desk, &mut window, EVERYWHERE, never_asks(Some(true)));
    assert_eq!(all(&mut desk), ["--model small --ask-nothing", "--model small", "--model small", "--model small"]);
    chooses(&mut desk, &mut window, here(), never_asks(Some(false)));
    assert_eq!(all(&mut desk)[0], "--model small");
}

/// It goes on with what it had, and that is nobody's explicit choice: what the user chooses later is for the next one.
#[test]
fn an_agent_that_goes_on_keeps_what_it_had_and_a_default_is_nobodys_word() {
    let (mut desk, mut window) = a_project();
    chooses(&mut desk, &mut window, here(), model("small"));
    let it = Wish { by_hand: true, ..wish(1, Talk::New) };
    let child = runs(&mut desk, &it);
    let row = |desk: &Desk| started::started(desk.model(), agent(1)).unwrap().clone();
    assert_eq!((row(&desk).chosen.model, row(&desk).applied.model), (None, Some((line("small"), From::Project))));
    ends(&mut desk, child);
    chooses(&mut desk, &mut window, here(), model("large"));
    let its = row(&desk);
    let on = Wish { talk: goes_on(its.conversation.as_ref().unwrap().local.as_str()), chosen: its.chosen, ..it };
    let child = runs(&mut desk, &on);
    assert!(args(&desk).ends_with("--model small"), "{}", args(&desk));
    assert_eq!((row(&desk).chosen.model, row(&desk).applied.model), (None, Some((line("small"), From::Before))));
    ends(&mut desk, child);
    // One that starts anew gets what holds now.
    runs(&mut desk, &Wish { anew: true, talk: Talk::New, ..on });
    assert!(args(&desk).ends_with("--model large"), "{}", args(&desk));
}

/// This adapter lets the program remember both settings unless somebody says them again, even with the same values.
#[test]
fn an_adapter_can_tell_what_was_said_now_from_what_the_agent_had_before() {
    let (mut desk, _) = a_project();
    let chosen = Chosen { model: Some(line("small")), thinking: Some(line("high")), ..Chosen::default() };
    let it = Wish { harness: "shares".parse().unwrap(), chosen: chosen.clone(), ..wish(1, Talk::New) };
    let child = runs(&mut desk, &it);
    let talk = goes_on(started::started(desk.model(), agent(1)).unwrap().conversation.as_ref().unwrap().local.as_str());
    ends(&mut desk, child);
    for (chosen, says) in [(Chosen::default(), false), (chosen, true)] {
        let child = runs(&mut desk, &Wish { talk: talk.clone(), chosen, ..it.clone() });
        assert_eq!(["--model small", "--effort high"].map(|what| args(&desk).contains(what)), [says; 2]);
        ends(&mut desk, child);
    }
}

/// A default that this Deckhand doesn't take falls away with all others, and that is said. What somebody says now is refused.
#[test]
fn saved_flags_fall_away_as_a_whole_and_what_is_said_now_is_refused() {
    let (mut desk, _) = a_project();
    let saves = |desk: &mut Desk, flags: &[&str]| {
        let row = serde_json::json!({ "flags": flags });
        desk.does(|cx| drop(cx.model[Harnesses].choices.insert((None, "scripted".parse().unwrap()), serde_json::from_value(row).unwrap())));
    };
    let mut n = 0;
    let mut begins = |desk: &mut Desk, own: &[&str]| {
        n += 1;
        let chosen = Chosen { flags: own.iter().map(|it| it.to_string()).collect(), ..Chosen::default() };
        let begun = starts(desk, &Wish { by_hand: true, chosen, ..wish(n, Talk::New) })?;
        self::begins(desk, begun.child);
        let args = args(desk);
        ends(desk, begun.child);
        Ok::<_, Refusal>((args, begun.warnings.iter().map(|it| it.as_str().to_string()).collect::<Vec<_>>().join(" ")))
    };
    let many = ["--fast"; 15];
    let cases: [(&[&str], &[&str]); 4] = [(&["--fast", "--go-on", "s3cret"], &[]), (&["--fast", "--model", "s3cret"], &[]), (&["--theme"], &["--fast"]), (&many, &["--theme", "s3cret"])];
    for (saved, own) in cases {
        saves(&mut desk, saved);
        let (args, warnings) = begins(&mut desk, own).unwrap();
        assert!(!args.contains("--fast") || own.contains(&"--fast"), "{args}");
        assert!(own.iter().all(|it| args.contains(it)), "{args}");
        assert!(warnings.contains("left out") && !warnings.contains("s3cret"), "{warnings:?}");
    }
    saves(&mut desk, &["--fast"]);
    assert_eq!(begins(&mut desk, &[]).unwrap().1, "");
    assert_eq!(code(&begins(&mut desk, &["--go-on"])), Some(ErrorCode::BadArguments));
    // What an agent had is a saved one, too: its harness can take less by now.
    let it = Wish { by_hand: true, chosen: Chosen { flags: vec!["--theme".into(), "dark".into()], ..Chosen::default() }, ..wish(30, goes_on("one")) };
    let child = runs(&mut desk, &it);
    ends(&mut desk, child);
    let old = Chosen { flags: vec!["--go-on".into(), "s3cret".into()], by_user: true, ..Chosen::default() };
    desk.does(|cx| cx.model[Harnesses].started.change(&agent(30)).unwrap().runs.as_mut().unwrap().chosen = old.clone());
    let begun = starts(&mut desk, &Wish { chosen: old, ..it }).unwrap();
    assert!(begun.warnings.iter().any(|it| it.as_str().contains("The flags that it had were left out")), "{:?}", begun.warnings);
    assert!(!args(&desk).contains("s3cret"));
}

/// The user has given a flag to this agent. It keeps that, and nobody gets it from them who isn't that agent.
#[test]
fn a_flag_that_weakens_is_kept_by_whom_the_user_gave_it_and_by_nobody_else() {
    let mut desk = desk();
    let chosen = Chosen { flags: vec!["--ask-nothing".into()], ..Chosen::default() };
    let given = Wish { by_hand: true, chosen: chosen.clone(), ..wish(1, goes_on("one")) };
    let row = |desk: &Desk, n| started::started(desk.model(), agent(n)).unwrap().clone();
    let child = runs(&mut desk, &given);
    assert!(row(&desk, 1).chosen.by_user);
    ends(&mut desk, child);
    // Somebody has it go on: it stays the user's word. One flag more is somebody else's.
    let on = Wish { by_hand: false, chosen: row(&desk, 1).chosen, ..given.clone() };
    let mut more = on.clone();
    more.chosen.flags.push("--nobody-knows".into());
    let refused = starts(&mut desk, &more).unwrap_err();
    assert!(refused.code() == ErrorCode::BadArguments && refused.message().contains("`--nobody-knows`"), "{refused:?}");
    let child = runs(&mut desk, &on);
    assert!(args(&desk).contains("--ask-nothing") && row(&desk, 1).chosen.by_user);
    ends(&mut desk, child);
    // Nobody is there: without what it had, and with no more than before.
    let begun = starts(&mut desk, &Wish { unwatched: true, ..on.clone() }).unwrap();
    begins(&mut desk, begun.child);
    assert!(!args(&desk).contains("--ask-nothing"), "{}", args(&desk));
    // Whoever says of another one that the user has said it isn't believed.
    let other = Wish { talk: Talk::New, chosen: Chosen { by_user: true, ..chosen.clone() }, ..wish(2, Talk::New) };
    assert_eq!(code(&starts(&mut desk, &other)), Some(ErrorCode::BadArguments));
    // A script of the user's gives its own by itself, and isn't the user at the window.
    runs(&mut desk, &Wish { gives_flags: true, ..other });
    assert!(args(&desk).contains("--ask-nothing"));
}

// ---- what can't be read, or isn't there any more

/// A row that a newer Deckhand wrote. (Nothing is chosen in the other project.)
fn unreadable(desk: &mut Desk) {
    unreadable_in(desk, r#"["prj_1","scripted"]"#);
}
fn unreadable_in(desk: &mut Desk, key: &str) {
    let key = ("harness_choices".to_string(), key.to_string());
    desk.there.0.borrow_mut().store.insert(key, r#"{"newer":1}"#.into());
    desk.restart(Ends::Killed);
    knows(desk);
    desk.attaches();
}
pub static HERE: Caller = Caller::UserHere {};
/// Whether it could begin, and what whoever asks is told, before anything of it is made.
pub fn may_as(desk: &mut Desk, who: &'static Caller, it: &Wish) -> Result<(), Refusal> {
    desk.tries(|cx| {
        cx.caller = who;
        looks(cx, it).map(drop)
    })
}

#[test]
fn what_nobody_can_read_only_the_user_at_this_window_goes_around_and_only_while_it_is_so() {
    let away: [&'static Caller; 3] =
        [Box::leak(Box::new(Caller::UserInBrowser { device: "dev_a1".parse().unwrap() })), Box::leak(Box::new(Caller::Agent { agent: agent(1), role: AgentRole::TabAgent })), &Caller::Core {}];
    let (mut desk, _) = a_project();
    let it = Wish { by_hand: true, ..wish(2, Talk::New) };
    let once = Wish { use_default_for_now: true, ..it.clone() };
    assert_eq!(code(&may_as(&mut desk, &HERE, &once)), Some(ErrorCode::BadArguments), "it can be read");
    unreadable(&mut desk);
    let told = may_as(&mut desk, &HERE, &it).unwrap_err();
    assert!(told.code() == ErrorCode::ChoicesUnreadable && told.message().contains("Start it once with the defaults"), "{told:?}");
    let Some(Detail::Choice(choice)) = told.detail() else { panic!("{told:?}") };
    assert_eq!((choice.project, &choice.account), (ProjectId::here(1), &None));
    for who in away {
        let told = may_as(&mut desk, who, &it).unwrap_err();
        assert!(told.code() == ErrorCode::ChoicesUnreadable && !told.message().contains("once"), "{who:?}: {told:?}");
        assert_eq!(code(&may_as(&mut desk, who, &once)), Some(ErrorCode::UserOnly), "{who:?}");
    }
    assert!(!has_row(&desk, 2));
    assert_eq!(code(&may_as(&mut desk, &HERE, &once)), None);
    // In another place nothing is wrong. Once the user has all start over, nothing is wrong here either.
    assert_eq!(code(&may_as(&mut desk, &HERE, &Wish { project: None, ..it.clone() })), None);
    let mut window = desk.window();
    assert!(shown(&desk, &HERE).choices_problem.is_some());
    assert_eq!(code(&does(&mut desk, &mut window, sets("scripted", here(), model("small")))), Some(ErrorCode::ChoicesUnreadable));
    desk.tries(|cx| AgentConfigureReset { change: None }.run(cx).map(drop)).unwrap();
    assert_eq!([code(&may_as(&mut desk, &HERE, &it)), code(&may_as(&mut desk, &HERE, &once))], [None, Some(ErrorCode::BadArguments)]);
}

/// Only one of the two rows can't be read. What the other one says is a choice all the same.
#[test]
fn whoever_goes_around_what_cant_be_read_has_what_can_be() {
    let once = Wish { use_default_for_now: true, by_hand: true, ..wish(2, Talk::New) };
    for (key, place, from) in [(r#"[null,"scripted"]"#, here(), From::Project), (r#"["prj_1","scripted"]"#, EVERYWHERE, From::Everywhere)] {
        let (mut desk, mut window) = a_project();
        signed::has_accounts(&mut desk, &["work"]);
        chooses(&mut desk, &mut window, place, account(Some("Work")));
        unreadable_in(&mut desk, key);
        login::goes_on(&mut desk);
        let picks = |desk: &Desk| choices::account(desk.model(), &once, adapter::of(desk.model(), &once.harness).unwrap()).map(|it| it.map(|it| (it.account.folder, it.from)));
        assert_eq!(picks(&desk).unwrap(), Some((super::place("/home/ada/.scripted-work"), from)), "{key}");
        assert_eq!(code(&may_as(&mut desk, &HERE, &once)), None);
        // It is gone, and nobody gets another one in silence.
        workspace::testing::files(&desk).delete("/home/ada/.scripted-work");
        desk.does(accounts::anew);
        login::goes_on(&mut desk);
        let gone = if from == From::Project { ErrorCode::ProjectChoiceGone } else { ErrorCode::NotFound };
        assert_eq!(code(&may_as(&mut desk, &HERE, &once)), Some(gone), "{key}");
    }
}

// ---- commands

/// Whether each choice is judged as what it is, by whoever decides about agents. When in doubt, it weakens.
#[test]
fn what_makes_an_agent_ask_less_says_so_before_anybody_allows_it() {
    let (mut desk, mut window) = a_project();
    signed::has_accounts(&mut desk, &["work"]);
    let about = |desk: &mut Desk, place, set| desk.tries(|cx| sets("scripted", place, set).about(cx)).unwrap();
    let is = |guarded, weakens| Target::new(Reach::AllLocal, Is::HarnessSetting { guarded, weakens });
    let steps: Vec<(At, HarnessSetting, bool, bool)> = vec![
        (here(), model("small"), false, false),
        (here(), flags("--fast"), false, false),
        (here(), flags("--ask-nothing"), false, true),
        (here(), flags("--fast"), false, false),
        (EVERYWHERE, flags("--fast"), true, false),
        (EVERYWHERE, flags("--unknown"), true, true),
        // (without one of its own the project has that one from then on)
        (here(), HarnessSetting::Flags(FlagsSetting { flags: None }), false, true),
        (here(), flags("not a flag"), false, true),
        (here(), account(Some("Work")), false, true),
        (here(), account(None), false, true),
        (EVERYWHERE, never_asks(Some(true)), true, true),
        (here(), never_asks(Some(false)), true, false),
        (here(), never_asks(None), true, true),
        (EVERYWHERE, HarnessSetting::Fallback(FallbackSetting { model: Some(line("other")) }), true, false),
        (here(), HarnessSetting::Use(UseSetting { on: Some(true) }), true, false),
    ];
    for (place, set, guarded, weakens) in steps {
        assert_eq!(about(&mut desk, place.clone(), set.clone()), is(guarded, weakens), "{set:?} in {place:?}");
        if !matches!(&set, HarnessSetting::Flags(it) if it.flags.as_ref().is_some_and(|it| it.as_str() == "not a flag")) {
            chooses(&mut desk, &mut window, place, set);
        }
    }
    unreadable(&mut desk);
    assert_eq!(about(&mut desk, here(), model("small")), is(false, true));
}

/// The state file says which agents may choose anything, and what makes one ask less a user sees first, on every level.
#[test]
fn an_agent_chooses_only_what_the_user_lets_it() {
    let (mut desk, mut window) = a_project();
    let mut agent = desk.agent(7, Level::Free);
    let refused = does(&mut desk, &mut agent, sets("scripted", here(), model("small"))).unwrap_err();
    assert_eq!(refused.code(), ErrorCode::NotPermitted);
    assert!(choice(&desk, &HERE, Some(1)).is_none());
    let role = AgentRole::TabAgent;
    for change in [PolicyChange::Control(PolicyControl { role, control: Control::Deckhand }), PolicyChange::Reach(PolicyReach { role, reach: Reach::AllLocal })] {
        does(&mut desk, &mut window, PolicySet { change, place: At::Project(ProjectId::here(7)) }).unwrap();
    }
    // Somebody says yes to it, and that is what is done.
    let mut asks = |desk: &mut Desk, window: &mut Someone, set| {
        desk.hears(&mut agent);
        desk.asks(&mut agent, sets("scripted", here(), set));
        let said = desk.answer(&mut agent);
        let before = choice(desk, &HERE, Some(1));
        let (ask, shown, token) = desk.question(window).unwrap_or_else(|| panic!("nobody is asked: {said:?}"));
        assert!(matches!(said, Heard::Asks(_, _, None)), "{said:?}");
        // Whoever else sees the question isn't told which model it is, as in Settings.
        for who in [Caller::UserInBrowser { device: "dev_a1".parse().unwrap() }, Caller::UserElsewhere { machine: deckhand_protocol::id::MachineId([7; 8]) }] {
            let seen = serde_json::to_string(&engine::questions(&See { model: desk.model(), who: &who, client: None })).unwrap();
            assert!(seen.contains("prj_1") && !seen.contains("private") && !seen.contains("s3cret"), "{who:?}: {seen}");
        }
        desk.asks(window, ConfirmAccept { ask, token });
        desk.hears(window);
        assert_ne!(choice(desk, &HERE, Some(1)), before);
        shown
    };
    assert_eq!(asks(&mut desk, &mut window, model("small")), "Set scripted model, prj_1 to another one, which isn't named here.");
    asks(&mut desk, &mut window, model("private/s3cret"));
    // The user can let it do so by itself. But not what makes one ask less.
    let change = PolicyChange::Act(PolicyAct { role, act: Act::ChangeSettings, decision: Decision::Allow });
    does(&mut desk, &mut window, PolicySet { change, place: At::Project(ProjectId::here(7)) }).unwrap();
    for set in [flags("--unknown s3cret"), flags("--ask-nothing")] {
        let shown = asks(&mut desk, &mut window, set);
        assert!(shown.contains("can ask less") && !shown.contains("s3cret"), "{shown}");
        chooses(&mut desk, &mut window, here(), HarnessSetting::Flags(FlagsSetting { flags: None }));
    }
    does(&mut desk, &mut agent, sets("scripted", here(), model("large"))).unwrap();
    let mut browser = desk.browser();
    for (place, set) in [(EVERYWHERE, flags("--fast")), (here(), model("small"))] {
        assert!(does(&mut desk, &mut browser, sets("scripted", place, set)).is_err());
    }
    for (place, set) in [(EVERYWHERE, flags("--fast")), (EVERYWHERE, account(None)), (here(), never_asks(Some(true)))] {
        assert_eq!(code(&does(&mut desk, &mut agent, sets("scripted", place, set))), Some(ErrorCode::UserOnly));
    }
}

/// Nothing of a choice that can't be is kept, and what stands behind a flag is in no refusal and in no question.
#[test]
fn a_choice_that_cant_be_changes_nothing_and_no_question_has_a_secret() {
    let (mut desk, mut window) = a_project();
    let before = desk.there.0.borrow().store.clone();
    for (harness, place, set, why) in [
        ("gemini", here(), model("small"), ErrorCode::Unsupported),
        ("scripted", At::Project(ProjectId::here(9)), model("small"), ErrorCode::NotFound),
        ("scripted", here(), model("--s3cret"), ErrorCode::BadArguments),
        ("scripted", here(), flags("--go-on s3cret"), ErrorCode::BadArguments),
        ("scripted", here(), flags("--model s3cret"), ErrorCode::BadArguments),
        ("scripted", here(), flags("--theme 's3cret"), ErrorCode::BadArguments),
        ("scripted", here(), account(Some("s3cret")), ErrorCode::NotFound),
        ("silent", here(), account(Some("work")), ErrorCode::NotFound),
    ] {
        let refused = does(&mut desk, &mut window, sets(harness, place, set.clone())).unwrap_err();
        assert_eq!(refused.code(), why, "{set:?}");
        assert!(matches!(set, HarnessSetting::Account(_)) || !refused.message().contains("s3cret"), "{refused:?}");
        assert!(desk.there.0.borrow().store == before);
    }
    let asks = |desk: &mut Desk, set| desk.tries(|cx| Ok::<_, Refusal>(sets("scripted", here(), set).asks(cx))).unwrap();
    let asked = asks(&mut desk, flags("--theme s3cret --unknown s3cret"));
    assert!(asked.contains("`--theme`, `--unknown`, with which it can ask less") && !asked.contains("s3cret"), "{asked}");
    signed::has_accounts(&mut desk, &["work"]);
    assert!(asks(&mut desk, account(Some("Work"))).contains("Work (/home/ada/.scripted-work)"));
}

/// With its quotes a line is longer than as somebody wrote it, and then nobody could be shown it to change it.
#[test]
fn flags_that_cant_be_shown_in_a_line_arent_saved() {
    let (mut desk, mut window) = a_project();
    let quotes = |n: usize| flags(&format!("--theme \"{}\"", "'".repeat(n)));
    assert_eq!(code(&does(&mut desk, &mut window, sets("scripted", here(), quotes(200)))), Some(ErrorCode::BadArguments));
    assert!(choice(&desk, &HERE, Some(1)).is_none());
    does(&mut desk, &mut window, sets("scripted", here(), quotes(100))).unwrap();
    let its = choice(&desk, &HERE, Some(1)).unwrap();
    assert!(its.flag_count == Some(1) && its.flags.is_some());
}

#[test]
fn a_change_goes_back_field_by_field_and_never_over_a_later_one() {
    let (mut desk, mut window) = a_project();
    let user = Caller::UserHere {};
    let its = |desk: &Desk| choice(desk, &user, Some(1)).map(|it| (it.model.map(|it| it.as_str().to_string()), it.flag_count));
    let small = chooses(&mut desk, &mut window, here(), model("small"));
    let fast = chooses(&mut desk, &mut window, here(), flags("--fast --theme x"));
    let large = chooses(&mut desk, &mut window, here(), model("large"));
    assert_eq!(its(&desk), Some((Some("large".into()), Some(2))));
    // (something else since)
    assert_eq!(code(&undoes(&mut desk, &mut window, small)), Some(ErrorCode::Stale));
    undoes(&mut desk, &mut window, fast).unwrap();
    assert_eq!(its(&desk), Some((Some("large".into()), None)));
    undoes(&mut desk, &mut window, large).unwrap();
    undoes(&mut desk, &mut window, small).unwrap();
    assert_eq!(its(&desk), None, "nothing is chosen any more, and there is no row");
    // All projects at once, and back. What holds everywhere stays.
    chooses(&mut desk, &mut window, here(), model("small"));
    chooses(&mut desk, &mut window, EVERYWHERE, model("large"));
    let all = does(&mut desk, &mut window, AgentConfigureReset { change: None }).unwrap().change.unwrap();
    assert_eq!((its(&desk), choice(&desk, &user, None).unwrap().model), (None, Some(line("large"))));
    // (the ledger knows of no later change of all: that one of them was changed only this row says)
    let later = chooses(&mut desk, &mut window, here(), model("large"));
    assert_eq!(code(&undoes(&mut desk, &mut window, all)), Some(ErrorCode::Stale));
    assert_eq!(its(&desk), Some((Some("large".into()), None)));
    undoes(&mut desk, &mut window, later).unwrap();
    undoes(&mut desk, &mut window, all).unwrap();
    assert_eq!(its(&desk), Some((Some("small".into()), None)));
    // Whoever isn't the user undoes none of it.
    let mut browser = desk.browser();
    assert!(does(&mut desk, &mut browser, AgentConfigureReset { change: Some(all) }).is_err());
    assert_eq!(code(&does(&mut desk, &mut window, AgentConfigureReset { change: Some(ChangeId::here(99)) })), Some(ErrorCode::NotFound));
}

#[test]
fn a_projects_choices_go_with_it() {
    let (mut desk, mut window) = a_project();
    let change = chooses(&mut desk, &mut window, here(), model("small"));
    chooses(&mut desk, &mut window, EVERYWHERE, model("large"));
    runs(&mut desk, &Wish { by_hand: true, ..wish(1, Talk::New) });
    workspace::testing::files(&desk).delete("/w/site");
    desk.does(|cx| forgets(cx, ProjectId::here(1)));
    let left: Vec<_> = desk.model()[Harnesses].choices.iter().map(|((project, _), _)| *project).chain(desk.model()[Harnesses].last.iter().map(|((project, _), _)| *project)).collect();
    assert_eq!(left, [None, None]);
    _ = undoes(&mut desk, &mut window, change);
}
fn forgets(cx: &mut Cx<'_>, project: ProjectId) {
    Harnesses::hear(cx, &model::News::new(workspace::News::Gone(project)));
}

// ---- who sees it

#[test]
fn raw_flags_and_a_projects_model_stay_on_this_machine() {
    let (mut desk, mut window) = a_project();
    signed::has_accounts(&mut desk, &["work"]);
    for (place, name) in [(here(), "private/s3cret"), (EVERYWHERE, "large")] {
        chooses(&mut desk, &mut window, place.clone(), model(name));
        chooses(&mut desk, &mut window, place, flags("--theme s3cret"));
    }
    chooses(&mut desk, &mut window, here(), account(Some("Work")));
    let shows = |who: &Caller| {
        let view = shown(&desk, who);
        serde_json::to_string(&(view.accounts, view.choices, in_start(&See { model: desk.model(), who, client: None }))).unwrap()
    };
    let here = shows(&Caller::UserHere {});
    assert!(here.contains("--theme s3cret") && here.contains("private/s3cret") && here.contains(".scripted-work"));
    let others = [
        Caller::UserInBrowser { device: "dev_a1".parse().unwrap() },
        Caller::Agent { agent: agent(1), role: AgentRole::TabAgent },
        Caller::Agent { agent: agent(1), role: AgentRole::Atlas },
        Caller::Script {},
        Caller::UserElsewhere { machine: deckhand_protocol::id::MachineId([7; 8]) },
    ];
    for who in &others {
        let seen = shows(who);
        // (an agent here may know which model its project has)
        assert_eq!(seen.contains("signed_in"), !matches!(who, Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. }));
        let is_away = !matches!(who, Caller::Agent { .. } | Caller::Script {});
        assert!(!seen.contains("--theme") && !seen.contains("/home/ada") && seen.contains("private/s3cret") != is_away, "{who:?}: {seen}");
        assert!(seen.contains("large") && seen.contains(r#""flag_count":1"#) == seen.contains("flag_count"), "{seen}");
    }
    // Nor in a question that whoever sees the one who asks is shown, wherever they are.
    let asks = |place, set| sets("scripted", place, set);
    let thinks = HarnessSetting::Model(ModelSetting { model: None, thinking: Some(line("s3cret")) });
    for set in [model("private/s3cret"), thinks, HarnessSetting::Fallback(FallbackSetting { model: Some(line("private/s3cret")) })] {
        let words = |desk: &mut Desk, place| desk.tries(|cx| Ok::<_, Refusal>(asks(place, set.clone()).asks(cx))).unwrap();
        let asked = words(&mut desk, self::here());
        assert!(!asked.contains("s3cret") && !asked.contains("private") && asked.contains("prj_1"), "{asked}");
        assert!(words(&mut desk, EVERYWHERE).contains("s3cret"), "what holds everywhere is everybody's to see");
    }
    // Nor is one in a log.
    let id: HarnessId = "scripted".parse().unwrap();
    assert!(!format!("{:?}", desk.model()[Harnesses].choices.get(&(None, id))).contains("s3cret"));
}
