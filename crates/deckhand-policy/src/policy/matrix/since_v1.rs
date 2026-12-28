//! Every command, from everybody who had one in v1, near and far, about everything that it can be about. What is right is v1's
//! own list, with the differences that are named beside it.

use deckhand_protocol::{
    authority::Is,
    policy::{Decision, Level, Reach},
};

use super::{
    v1::{
        EVERYBODY, NAMED, V1, Who1, all_facts, all_settings, before, fact,
        rights::{Mode, Settings},
        saved, target, v1,
    },
    *,
};

/// The word that a difference from v1 is named with, if there is one for this. What is less than one of v1's commands for it can be
/// more than another, and both are named: then `less` says what is right on a preset.
fn named(who: Who1, command: CommandName, target: &Target, settings: &Settings) -> Option<&'static str> {
    let word_for = |is_it: &dyn Fn(&str) -> bool| {
        let covers = |(word, all, place, commands, _): &&(&'static str, &[Who1], &str, &str, &str)| {
            is_it(word) && all.contains(&who) && commands.split(' ').any(|it| it == command.as_str()) && covers(place, target.at, fact(&target.is))
        };
        NAMED.iter().find(covers).map(|(word, ..)| *word)
    };
    let on_this = format!("less on {:?}", settings.level);
    let is_preset = *settings == Settings::level(settings.level);
    word_for(&|word| word == "less" || is_preset && word == on_this).map(|_| "less").or_else(|| word_for(&|word| !word.starts_with("less")))
}
/// `foreign muted @own_session..linked_projects, atlas @local`: some facts, and how far away. Without a word: all of them.
fn covers(place: &str, at: Reach, fact: &str) -> bool {
    let reach = |word: &str| serde_json::from_value::<Reach>(word.into()).unwrap();
    let is_there = |far: &str| match far.trim_start_matches('@').split_once("..") {
        _ if far == "@local" => at <= Reach::AllLocal,
        Some((first, last)) => (reach(first)..=reach(last)).contains(&at),
        None => reach(&far[1..]) == at,
    };
    place.split(", ").any(|one| {
        let (far, facts): (Vec<_>, Vec<_>) = one.split_whitespace().partition(|word| word.starts_with('@'));
        (facts.is_empty() || facts.contains(&fact)) && far.first().is_none_or(|far| is_there(far))
    })
}

/// What a named difference comes to on a preset, where that isn't what its word says by itself: `new` and `more` that it is done,
/// `part` that it is done like the easiest of v1's, `less` that it is refused. By hand, and why.
type ByHand = (&'static [Level], &'static [Who1], &'static str, &'static str, Decision, &'static str);
const BY_HAND: &[ByHand] = {
    use {Decision::*, Level::*, Who1::*};
    &[
        (Level::ALL, &[Atlas, Script], "atlas foreign muted other_account", "agent.stop", Ask, "it ends in a tab of the user's: closing one asks on every preset, as in v1"),
        (Level::ALL, &[Job], "atlas foreign muted", "agent.stop", Deny, "the same, and nobody is there to say yes to a job"),
        (&[Strict], &[Tab], "foreign", "agent.interrupt", Ask, "§3.14 E: like agent.send, asks on Strict for another tab's agent"),
        (&[Strict], &[Atlas, Job, Tab], "atlas", "agent.interrupt", Deny, "§3.14 E: on Strict, no agent can interrupt Atlas"),
        (&[Strict, Balanced], &[Atlas, Script], "beyond_author", "job.create job.save job.set_enabled job.set_owner", Ask, "D19: outside its author's limits it asks"),
        (&[Free], &[Atlas, Script], "beyond_author", "job.create job.save job.set_enabled job.set_owner", Allow, "D19: except on Free"),
        (Level::ALL, &[Plugin], "beyond_author", "job.create", Ask, "no preset is about plugins, so none lets one do it without a yes"),
        (&[Strict, Balanced], &[Atlas], "", "memory.pin", Ask, "§3.16 B: asks, except on Free"),
        (&[Balanced], &[Tab], "", "memory.pin", Ask, "the same"),
        (&[Balanced], &[Atlas, Tab], "pinned @own_session..same_project", "memory.note", Ask, "the same: a note that is saved pinned"),
        (&[Balanced], &[Atlas], "pinned @linked_projects..all_local", "memory.note", Ask, "the same"),
        (&[Free], &[Atlas, Job, Tab], "pinned @own_session..same_project", "memory.note", Allow, "the same: except on Free"),
        (&[Free], &[Atlas], "pinned @linked_projects..all_local", "memory.note", Allow, "the same"),
        (&[Strict], &[Atlas], "", "memory.undo", Ask, "as in v1, where Atlas changed no notes on Strict without a yes"),
        (&[Balanced], &[Job], "", "memory.pin", Deny, "§3.16 B, and nobody is there to say yes to a job"),
        (&[Strict], &[Job, Tab], "", "memory.pin memory.forget memory.undo", Deny, "as in v1, where they wrote no notes on Strict, and had neither of these"),
    ]
};

pub(super) struct Case<'a> {
    pub settings: &'a Settings,
    pub command: CommandName,
    pub about: Target,
    pub who: Who1,
}
impl Case<'_> {
    /// `who`: this one, or somebody who could answer for them.
    pub fn right(&self, v1: &V1, who: Who1) -> Right {
        let olds = v1.of.get(&self.command).map_or(&[][..], Vec::as_slice);
        let then = || olds.iter().map(|old| before(v1, old, who, &self.about, self.settings));
        let (most, least) = (then().max().unwrap_or(Decision::Deny), then().min().unwrap_or(Decision::Deny));
        let word = named(who, self.command, &self.about, self.settings);
        let at_most = match word {
            Some("new" | "more") => Decision::Allow,
            // (`less`: than the easiest of v1's commands for it. Another can have been stricter still)
            Some("part" | "less") => most,
            _ => least,
        };
        if *self.settings != Settings::level(self.settings.level) {
            // (what v1 let nobody do by hand, nobody may now. That it lets them do no less was only promised for the presets.)
            return Right::AtMost(at_most);
        }
        let by_hand = |(levels, all, place, commands, ..): &&ByHand| {
            levels.contains(&self.settings.level) && all.contains(&who) && commands.split(' ').any(|it| it == self.command.as_str()) && covers(place, self.about.at, fact(&self.about.is))
        };
        // (one that is refused in any case, like a note far away, isn't more by that)
        let by_hand = BY_HAND.iter().find(by_hand).filter(|_| word.is_some() || least > Decision::Deny).map(|it| it.4);
        Right::Just(by_hand.unwrap_or(if word == Some("less") { Decision::Deny } else { at_most }))
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Right {
    Just(Decision),
    AtMost(Decision),
}

/// Every way it can end for each. (What can't come up is as wrong as what is missing.)
pub(super) const ENDS: [(Who1, &str); 8] = [
    (Who1::Here, "done user_only"),
    (Who1::Browser, "asked done user_only"),
    (Who1::Elsewhere, "done user_only"),
    (Who1::Atlas, "asked done muted not_found not_permitted proposed taken_over user_only"),
    (Who1::Job, "done muted not_found not_permitted out_of_reach taken_over unattended user_only"),
    (Who1::Tab, "asked done muted not_found not_permitted out_of_reach proposed taken_over user_only"),
    (Who1::Script, "asked done not_permitted taken_over user_only"),
    (Who1::Plugin, "asked done taken_over user_only"),
];

fn what() -> Vec<(CommandName, Is)> {
    CommandName::ALL.iter().flat_map(|command| all_facts(*command).into_iter().map(move |is| (*command, is))).collect()
}
pub(super) fn presets() -> Vec<Settings> {
    Level::ALL.iter().map(|level| Settings::level(*level)).collect()
}
/// Each of `ENDS`, where v1 had these settings.
pub(super) fn everybody(settings: &Settings) -> (Room, [Who; ENDS.len()]) {
    // (as a user of v1 has them: from their file)
    let mut room = Room::with_users(&[imported(&saved(settings))]);
    room.desk.does(|cx| {
        for (n, role) in (1..).zip(AgentRole::ALL) {
            begins(cx, agent(n), Origin::new(StartedBy::User { role: *role, asked: None }, Some(project(1)), Confinement::None, true)).unwrap();
        }
    });
    let all = ENDS.map(|(who, _)| match who {
        Who1::Here => WINDOW,
        Who1::Browser => BROWSER,
        Who1::Elsewhere => MACHINE,
        Who1::Script => room.comes(Caller::Script {}, Gets::Nothing),
        Who1::Plugin => room.plugin(),
        Who1::Atlas => room.agent(1, AgentRole::Atlas),
        Who1::Tab => room.agent(2, AgentRole::TabAgent),
        Who1::Job => room.agent(3, AgentRole::Job),
        Who1::Content | Who1::AtlasAway => unreachable!("they send nothing here"),
    });
    (room, all)
}
/// Each by its place in: what, who, how far, and which settings.
fn each(what: &str, how: How, settings: &[Settings], mut cases: Vec<[usize; 4]>) -> Counts {
    let (v1, commands, about) = (v1(), commands::one_of_each(), self::what());
    let mut counts = Counts::default();
    cases.sort_by_key(|case| case[3]);
    for some in cases.chunk_by(|a, b| a[3] == b[3]).flat_map(|same| same.chunks(500)) {
        let settings = &settings[some[0][3]];
        let (mut room, senders) = everybody(settings);
        for [it, who, at, _] in some {
            let ((command, is), at) = (about[*it], Reach::ALL[*at]);
            let case = Case { settings, command, about: target(ENDS[*who].0, command, at, is), who: ENDS[*who].0 };
            // (only the window approves of what is stored)
            let whole = if *who == WINDOW { CommandName::ProposalApprove } else { CommandName::Help };
            let end = room.sends_as(how, senders[*who], &commands[&whole], &commands[&command], case.about);
            counts.add(&case.who, &end);
            let now = match end {
                End::Refused(_) => Decision::Deny,
                End::Asked | End::Proposed => Decision::Ask,
                End::Done => Decision::Allow,
            };
            let right = match case.right(&v1, case.who) {
                Right::Just(it) => now == it,
                Right::AtMost(it) => now <= it,
            };
            assert!(right, "{command}, {:?}, {}, {at:?}, {settings:?}: {end:?}, and right is {:?}", case.who, fact(&is), case.right(&v1, case.who));
            if end == End::Asked {
                // Another machine answers only its own requests, and only if it could have sent the command. (Where a place of the user's
                // has less than in v1, as a browser has for a pinned note, it has that with any settings.)
                let has_less = |who| named(who, command, &case.about, settings) == Some("less");
                let may = |who: &Who| {
                    let who = ENDS[*who].0;
                    (who != Who1::Elsewhere || who == case.who) && !has_less(who) && matches!(case.right(&v1, who), Right::Just(Decision::Allow) | Right::AtMost(Decision::Allow))
                };
                room.is_answered(&commands[&command], &USERS.into_iter().filter(may).collect::<Vec<_>>());
            }
        }
    }
    counts.say(what);
    counts
}
/// In these any two of a command with what it is about, a caller, how far away it is, and a preset come together.
fn ordinary() -> Vec<[usize; 4]> {
    let what = what();
    let mut cases = every_pair([what.len(), ENDS.len(), Reach::ALL.len(), presets().len()]);
    // Pairs alone needn't put all four together to reach these outcomes.
    for (command, who, at, level) in [
        // The only command a setting refuses a script, and only on Strict.
        (CommandName::SkillWrite, Who1::Script, Reach::OwnSession, Level::Strict),
        // A tab agent needs a yes to pin a note in its own project on Balanced.
        (CommandName::MemoryPin, Who1::Tab, Reach::SameProject, Level::Balanced),
    ] {
        cases.push([
            what.iter().position(|(it, _)| *it == command).unwrap(),
            ENDS.iter().position(|(it, _)| *it == who).unwrap(),
            Reach::ALL.iter().position(|it| *it == at).unwrap(),
            Level::ALL.iter().position(|it| *it == level).unwrap(),
        ]);
    }
    cases
}
#[test]
fn what_v1_let_each_caller_do_is_what_happens() {
    let counts = each("since v1", How::ByItself, &presets(), ordinary());
    for (who, ends) in ENDS {
        assert_eq!(counts.of(&who).keys().copied().collect::<Vec<_>>().join(" "), ends, "{who:?}");
    }
}
#[test]
#[ignore = "the same for long: the rest of them, half a minute"]
fn all_of_it_on_strict() {
    all_of_it(0);
}
#[test]
#[ignore = "the same for long: the rest of them, half a minute"]
fn all_of_it_on_balanced() {
    all_of_it(1);
}
#[test]
#[ignore = "the same for long: the rest of them, half a minute"]
fn all_of_it_on_free() {
    all_of_it(2);
}
/// All that an ordinary run leaves out.
fn all_of_it(level: usize) {
    let (sizes, looked_at) = ([what().len(), ENDS.len(), Reach::ALL.len()], BTreeSet::from_iter(ordinary()));
    let cases = (0..sizes.iter().product()).map(|n| place(n, sizes)).map(|[what, who, at]| [what, who, at, level]);
    each("since v1, the rest", How::ByItself, &presets(), cases.filter(|case| !looked_at.contains(case)).collect());
}
/// Every command with each of the settings that v1 could have: 144 that make a difference somewhere.
#[test]
#[ignore = "the same for long: 90,000 cases, a minute"]
fn no_setting_of_v1s_gives_anybody_more() {
    let settings = all_settings();
    each("since v1, by hand", How::ByItself, &settings, every_pair([what().len(), ENDS.len(), Reach::ALL.len(), settings.len()]));
}

/// The last of v1's callers: what a tab shows, and the program that shows it. They reported what is internal now, and had none of
/// what is a command. Here they can't even say hello as somebody who sends one.
#[test]
fn what_a_tab_shows_sends_nothing() {
    let v1 = v1();
    assert_eq!(EVERYBODY.into_iter().filter(|who| !ENDS.iter().any(|(it, _)| it == who)).collect::<Vec<_>>(), [Who1::Content]);
    let theirs: Vec<_> = v1.may.iter().filter(|(_, may)| may.contains(&Who1::Content)).map(|(command, _)| command).collect();
    assert!(!theirs.is_empty() && !v1.of.values().flatten().any(|old| theirs.contains(&old)), "{theirs:?}");
    let mut room = Room::new(&[]);
    for caller in [Caller::App { tab: "tab_1".parse().unwrap() }, Caller::TabHost { tab: "tab_1".parse().unwrap() }] {
        let refused = room.tries(caller.clone(), Gets::Nothing).map(|it| it.run).unwrap_err();
        assert_eq!(refused.code(), deckhand_protocol::error::ErrorCode::UnknownToken, "{caller:?}");
    }
}

/// What the user approves of is done as if they had sent it, and so is whatever else is done for somebody by something they sent.
#[test]
fn a_part_of_something_is_judged_like_what_is_sent() {
    a_part_of_something(5);
}
#[test]
#[ignore = "the same for long: every pair"]
fn every_part_of_something_is_judged_like_what_is_sent() {
    a_part_of_something(1);
}
/// One case in so many.
fn a_part_of_something(every: usize) {
    let settings = presets();
    let what = what();
    let mut cases = every_pair([what.len(), ENDS.len(), Reach::ALL.len(), settings.len()]);
    cases.retain(|[it, ..]| ![CommandName::Help, CommandName::ProposalApprove].contains(&what[*it].0));
    let cases = cases.into_iter().step_by(every).collect();
    each("since v1, as a part", How::AsAPart, &settings, cases);
}

/// v1 asked nobody about an agent that had ended (`pi_restart`, `claude_restart`): that is `agent.resume` now. About several that
/// run it asked some each time, and went by what was set for the others. And whoever asks, what would be lost is a question.
#[test]
fn who_is_asked_before_agents_start_anew_is_as_it_was() {
    let (v1, commands) = (v1(), commands::one_of_each());
    let several = |command: &str, which: &str| {
        let which = if which == "all" { serde_json::json!({ "kind": "all", "harness": "claude" }) } else { serde_json::json!({ "kind": "changed", "harness": "claude", "offer": "files" }) };
        serde_json::from_value::<Command>(serde_json::json!({ "type": command, "which": which })).unwrap()
    };
    // (for scripts v1's own default was to ask: here nobody is asked by their settings)
    let mut unasked = Settings::level(Level::Free);
    unasked.confirm = unasked.confirm.map(|it| it.map(|_| Mode::Auto));
    let mut seen = BTreeSet::new();
    for settings in presets().into_iter().chain([unasked]) {
        let (mut room, all) = everybody(&settings);
        for (sender, (who, _)) in all.into_iter().zip(ENDS).filter(|(_, (who, _))| [Who1::Atlas, Who1::Job, Who1::Script, Who1::Plugin].contains(who)) {
            let at = |is| Target::new(Reach::SameProject, is);
            let is = |end: &End| match end {
                End::Refused(_) => Decision::Deny,
                End::Asked | End::Proposed => Decision::Ask,
                End::Done => Decision::Allow,
            };
            let ended = Target { harmless: true, ..at(Is::NewAgent { beside: true, started: false, other_account: false }) };
            assert_eq!(room.sends(sender, &commands[&CommandName::AgentResume], ended), End::Done, "{who:?} {settings:?}");
            // (with a prompt it is told something, and v1 had none there: that is a message)
            let told = Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: false };
            let [message, prompt] = [(CommandName::AgentSend, at(told)), (CommandName::AgentResume, Target { harmless: false, ..ended })].map(|(command, about)| {
                let raw = room.sends(sender, &commands[&command], about);
                let end = is(&raw);
                if raw == End::Asked {
                    room.says_no();
                }
                end
            });
            assert_eq!(prompt, message, "{who:?} {settings:?}");
            let [reloads, restarts] = [Is::Reload { several: true, other_account: false }, Is::Restart { several: true, other_account: false }].map(at);
            let one = at(Is::Restart { several: false, other_account: false });
            for (command, about, old) in [
                (several("agent.reload", "changed"), reloads, "pi_reload_all"),
                (several("agent.reload", "all"), reloads, "pi_reload_all"),
                // (Atlas went by its settings for Pi's tabs, and was asked each time about Claude's: here it has the easier of the two)
                (several("agent.restart", "changed"), restarts, if who == Who1::Atlas { "pi_restart_updated" } else { "claude_restart_changed" }),
                (several("agent.restart", "all"), restarts, if who == Who1::Atlas { "pi_restart_updated" } else { "claude_restart_changed" }),
                (commands[&CommandName::AgentRestart].clone(), one, "restart_session"),
            ] {
                let end = is(&room.sends(sender, &command, about));
                assert_eq!(end, before(&v1, old, who, &about, &settings), "{who:?} {command:?} {settings:?}");
                if end == Decision::Ask {
                    room.says_no();
                }
                let losing = is(&room.sends(sender, &command, Play { lost: Some("npm still runs."), ..about.into() }));
                assert_eq!(losing, if who == Who1::Job { Decision::Deny } else { end.min(Decision::Ask) }, "{who:?} {command:?}, and something is lost");
                if losing == Decision::Ask {
                    room.says_no();
                }
                seen.insert((who, old, end));
            }
        }
    }
    let of = |who, old| seen.iter().filter(|it| (it.0, it.1) == (who, old)).map(|it| it.2).collect::<Vec<_>>();
    use Decision::*;
    assert_eq!([of(Who1::Atlas, "pi_reload_all"), of(Who1::Script, "pi_reload_all"), of(Who1::Plugin, "pi_reload_all")], [vec![Ask], vec![Ask, Allow], vec![Ask]]);
    assert_eq!([Who1::Script, Who1::Plugin].map(|who| of(who, "claude_restart_changed")), [[Ask], [Ask]]);
    assert_eq!([Who1::Atlas, Who1::Script, Who1::Plugin].map(|who| of(who, "restart_session")), [vec![Ask, Allow], vec![Deny], vec![Deny]]);
}

/// v1 looked at what was set about files only for Atlas and jobs, and only outside their own folders. A script or a plugin was
/// never asked before it made or moved one, nor anybody before they saved in the editor.
#[test]
fn only_agents_are_asked_about_files_and_only_outside_their_project() {
    let (old, commands) = (v1(), commands::one_of_each());
    for settings in presets() {
        let (mut room, senders) = everybody(&settings);
        for (at, (sender, (who, _))) in [Reach::OwnSession, Reach::SameProject, Reach::AllLocal].into_iter().flat_map(|at| senders.into_iter().zip(ENDS).map(move |it| (at, it))) {
            if ![Who1::Script, Who1::Plugin, Who1::Atlas].contains(&who) {
                continue;
            }
            let thing = |command| target(who, command, at, Is::Thing { started: false, taken_over: false });
            assert_eq!(room.sends(sender, &commands[&CommandName::DocSave], thing(CommandName::DocSave)), End::Done, "{who:?} {at:?}");
            for (command, was) in [(CommandName::FileCreate, "create_file"), (CommandName::FileCreateFolder, "create_dir"), (CommandName::FileMove, "rename_path"), (CommandName::FileCopy, "fs_copy")]
            {
                let asks = who == Who1::Atlas && at == Reach::AllLocal && settings.level < Level::Free;
                assert_eq!(before(&old, was, who, &thing(command), &settings), if asks { Decision::Ask } else { Decision::Allow }, "{was} {who:?} {at:?}");
                assert_eq!(room.sends(sender, &commands[&command], thing(command)), if asks { End::Asked } else { End::Done }, "{command} {who:?} {at:?}");
                if asks {
                    room.says_no();
                }
            }
        }
        let script = Who1::Script;
        for name in ["doc_save", "save_file"] {
            assert_eq!(before(&old, name, script, &target(script, CommandName::DocSave, Reach::AllLocal, Is::Thing { started: false, taken_over: false }), &settings), Decision::Allow, "{name}");
        }
    }
}
