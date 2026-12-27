//! What this domain holds, seen from outside: by the command, the view, and the front door that others use.

pub(crate) mod control;

use std::collections::BTreeSet;

use deckhand_protocol::{
    message::{ClientMessage, Facts},
    policy::Level as PolicyLevel,
    settings::{NoticeSound, NotifyWhen},
    view::ViewName,
};
use serde_json::{Value, json};

use super::*;
use crate::engine::testing::{
    Desk, Ends,
    Heard::{self, Done as Did, Refused},
    Someone, a_machine, for_script, may,
};
use crate::probe::Probe;

fn a_desk() -> (Desk, Someone) {
    let mut desk = Desk::new();
    desk.does(|cx| cx.model[Probe].set("listens", "x"));
    let window = watches(&mut desk, |desk| desk.window());
    (desk, window)
}
fn watches(desk: &mut Desk, comes: impl FnOnce(&mut Desk) -> Someone) -> Someone {
    let mut who = comes(desk);
    desk.watch(&mut who, &[ViewName::Settings]);
    who
}
fn setting(name: &str, value: Value) -> Setting {
    serde_json::from_value(json!({ "name": name, "value": value })).unwrap()
}
fn sets(desk: &mut Desk, who: &mut Someone, setting: Setting) -> Heard {
    desk.asks(who, SettingSet { setting });
    desk.answer(who)
}
/// All that somebody is shown.
fn shown(desk: &mut Desk, who: &mut Someone) -> Vec<Setting> {
    desk.hears(who);
    who.views.views().settings.as_ref().unwrap().settings.0.clone()
}
/// What the domains that listen heard since this was last asked, but not what a window says of itself.
fn news(desk: &mut Desk) -> Vec<String> {
    heard(desk).into_iter().filter(|it| !it.starts_with("Front") && !it.starts_with("Window")).collect()
}
fn all_news(desk: &mut Desk) -> Vec<String> {
    heard(desk)
}
fn heard(desk: &mut Desk) -> Vec<String> {
    let heard = desk.model()[Probe].live("settings").unwrap_or_default().lines().filter(|line| !line.is_empty()).map(String::from).collect();
    desk.does(|cx| cx.model[Probe].set_live("settings", ""));
    heard
}
/// The rows of this domain in the store.
fn stored(desk: &Desk) -> Vec<(String, String, String)> {
    let world = desk.there.0.borrow();
    let own = world.store.iter().filter(|((table, _), _)| ["settings", "close_rules", "system_light"].contains(&&**table));
    own.map(|((table, key), row)| (table.clone(), key.clone(), row.clone())).collect()
}
fn views_sent(desk: &Desk) -> usize {
    desk.there.0.borrow().trail.iter().filter(|it| it.starts_with("view.")).count()
}
fn says(desk: &mut Desk, who: &Someone, light: bool) {
    let facts = Facts { focused: true, hidden: false, usage_visible: None, light: Some(light), scale: None, fps: None };
    desk.says(who, &ClientMessage::Facts(facts));
}
/// A Deckhand that has these rows, which a later version wrote.
fn after_a_later_version(rows: &[(&str, Value, Value)]) -> (Desk, Someone) {
    let mut desk = Desk::new();
    for (table, key, row) in rows {
        desk.there.0.borrow_mut().store.insert((table.to_string(), key.to_string()), row.to_string());
    }
    desk.restart(Ends::Killed);
    let window = watches(&mut desk, |desk| desk.window());
    (desk, window)
}
fn of_harness(harness: &str, rule: &str) -> Setting {
    setting("close_confirm", json!({ "kind": "agent", "rule": rule, "harness": harness }))
}
/// One other value for each, and for a rule of either kind.
fn others() -> Vec<Setting> {
    let by = json!({ "bell": false, "system": "always", "sound": "glass" });
    vec![
        setting("theme", json!("warm")),
        setting("appearance", json!("light")),
        setting("text_size", json!("large")),
        setting("terminal_text_size", json!(9)),
        setting("reduce_motion", json!(true)),
        setting("dim_panes", json!(false)),
        setting("keep_sessions", json!(false)),
        setting("tidy_projects", json!(false)),
        setting("atlas_notifications", json!(false)),
        setting("notifications", json!({ "finished": by, "waiting": by, "errors": by, "jobs": by, "dock_badge": false })),
        setting("stall_minutes", json!(1440)),
        setting("subagent_hours", json!(168)),
        setting("close_confirm", json!({ "kind": "shell", "rule": "never" })),
        setting("close_confirm", json!({ "kind": "agent", "rule": "always", "harness": "pi" })),
    ]
}

/// No client works out what counts as long as nothing is set: all of it is there, as v1 begins.
#[test]
fn a_new_deckhand_shows_every_setting_as_v1_begins() {
    let (mut desk, mut window) = a_desk();
    let all = shown(&mut desk, &mut window);
    let by = |system, sound| json!({ "bell": true, "system": system, "sound": sound });
    let mut at_first = vec![
        json!({ "name": "theme", "value": "deckhand" }),
        json!({ "name": "appearance", "value": "dark" }),
        json!({ "name": "text_size", "value": "default" }),
        json!({ "name": "terminal_text_size", "value": 0 }),
        json!({ "name": "reduce_motion", "value": false }),
        json!({ "name": "dim_panes", "value": true }),
        json!({ "name": "keep_sessions", "value": true }),
        json!({ "name": "tidy_projects", "value": true }),
        json!({ "name": "atlas_notifications", "value": true }),
        json!({ "name": "notifications", "value": {
            "finished": by("never", "none"), "waiting": by("background", "tink"), "errors": by("background", "none"), "jobs": by("background", "none"), "dock_badge": true,
        } }),
        json!({ "name": "stall_minutes", "value": 15 }),
        json!({ "name": "subagent_hours", "value": 6 }),
    ];
    at_first.extend(["agent", "shell", "editor", "diff", "markdown", "image", "browser", "app", "changes"].map(|kind| json!({ "name": "close_confirm", "value": { "kind": kind, "rule": "auto" } })));
    assert_eq!(serde_json::to_value(&all).unwrap(), json!(at_first));
    assert_eq!(all.iter().map(Setting::name).collect::<BTreeSet<_>>(), SettingName::ALL.iter().copied().collect());
    assert_eq!(stored(&desk), [], "nobody has set anything");
}

/// Whoever sees the settings is shown the new value, the next core has it, and those who go by it hear of it once. What is so already
/// is written nowhere, and nobody is told.
#[test]
fn each_setting_is_stored_shown_and_there_again() {
    let (mut desk, mut window) = a_desk();
    let mut others_too = [watches(&mut desk, |desk| desk.browser()), watches(&mut desk, |desk| desk.program(for_script()))];
    let all = others();
    assert_eq!(all.iter().map(Setting::name).collect::<BTreeSet<_>>().len(), SettingName::ALL.len(), "one of each");
    for it in &all {
        assert!(!shown(&mut desk, &mut window).contains(it), "{it:?} is another value");
        assert_eq!(sets(&mut desk, &mut window, it.clone()), Did, "{it:?}");
        let heard = news(&mut desk);
        assert_eq!(heard[0], format!("Set({:?})", it.name()));
        assert_eq!(&heard[1..], if matches!(it, Setting::Theme(_) | Setting::Appearance(_)) { &["Colours"][..] } else { &[] }, "{it:?}");
        assert!(shown(&mut desk, &mut window).contains(it), "{it:?}");
        let before = (stored(&desk), views_sent(&desk));
        assert_eq!(sets(&mut desk, &mut window, it.clone()), Did);
        assert_eq!(((stored(&desk), views_sent(&desk)), news(&mut desk)), (before, vec![]), "{it:?} was so already");
    }
    let now = shown(&mut desk, &mut window);
    others_too.iter_mut().for_each(|who| assert_eq!(shown(&mut desk, who), now, "{:?}", who.welcome.caller));
    desk.restart(Ends::Killed);
    let mut window = watches(&mut desk, |desk| desk.window());
    assert_eq!(shown(&mut desk, &mut window), now);
    // With a full disk nothing changes.
    desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
    assert_eq!(sets(&mut desk, &mut window, setting("theme", json!("ghostty"))), Refused(ErrorCode::DiskFull));
    assert_eq!(shown(&mut desk, &mut window), now);
}

/// Agents and scripts change how things look. All else is the user's, and what reaches them while they look elsewhere is set here.
#[test]
fn who_may_set_what() {
    use SettingName as N;
    for it in others() {
        let (mut desk, mut window) = a_desk();
        let mut callers = [desk.browser(), desk.agent(1, PolicyLevel::Free), desk.program(for_script())];
        desk.does(|cx| may(cx, 1, PolicyLevel::Free, Some(Reach::AllLocal)));
        let looks = matches!(it.name(), N::Theme | N::Appearance | N::TextSize | N::TerminalTextSize | N::ReduceMotion | N::DimPanes);
        let is_here = matches!(it.name(), N::Notifications | N::AtlasNotifications);
        for (who, may) in callers.iter_mut().zip([!is_here, looks, looks]) {
            let before = shown(&mut desk, &mut window);
            let is = if may { Did } else { Refused(ErrorCode::UserOnly) };
            assert_eq!(sets(&mut desk, who, it.clone()), is, "{it:?} by {:?}", who.welcome.caller);
            assert_eq!(shown(&mut desk, &mut window) == before, !may || before.contains(&it), "{it:?}");
        }
    }
}

#[test]
fn a_value_that_makes_no_sense_is_refused() {
    let (mut desk, mut window) = a_desk();
    for no in [json!(1), json!(8), json!(29), json!(u16::MAX)] {
        assert_eq!(sets(&mut desk, &mut window, setting("terminal_text_size", no.clone())), Refused(ErrorCode::BadArguments), "{no}");
    }
    for no in [json!(0), json!(1441)] {
        assert_eq!(sets(&mut desk, &mut window, setting("stall_minutes", no.clone())), Refused(ErrorCode::BadArguments), "{no}");
    }
    for no in ["mine", "", "Deckhand", "../warm"] {
        assert_eq!(sets(&mut desk, &mut window, setting("theme", json!(no))), Refused(ErrorCode::BadArguments), "{no}");
    }
    for no in [0, 169, u16::MAX] {
        assert_eq!(sets(&mut desk, &mut window, Setting::SubagentHours(no)), Refused(ErrorCode::BadArguments), "{no}");
    }
    // (14 points are the look's own size, which is so already)
    assert_eq!(sets(&mut desk, &mut window, Setting::TerminalTextSize(14)), Did);
    assert_eq!((stored(&desk), news(&mut desk)), (vec![], vec![]));
    for (yes, is) in [(28, 28), (14, 0), (9, 9), (0, 0)] {
        assert_eq!(sets(&mut desk, &mut window, Setting::TerminalTextSize(yes)), Did);
        assert!(shown(&mut desk, &mut window).contains(&Setting::TerminalTextSize(is)), "{yes}");
    }
    // Each size of Deckhand's own text is one, and that of the terminals stays.
    for size in [TextSize::Small, TextSize::Medium, TextSize::Large, TextSize::Default] {
        assert_eq!(sets(&mut desk, &mut window, Setting::TextSize(size)), Did);
        let all = shown(&mut desk, &mut window);
        assert!(all.contains(&Setting::TextSize(size)) && all.contains(&Setting::TerminalTextSize(0)), "{size:?}");
    }
    // Two looks were called something else once.
    for (name, is) in [("graphite", "standard"), ("study06", "deckhand"), ("ghostty", "ghostty")] {
        assert_eq!(sets(&mut desk, &mut window, setting("theme", json!(name))), Did);
        assert!(shown(&mut desk, &mut window).contains(&setting("theme", json!(is))), "{name}");
        assert_eq!(desk.model()[Settings].colours().0, is);
    }
}

#[test]
fn of_the_notices_only_what_is_named_changes() {
    let (mut desk, mut window) = a_desk();
    let by = |bell, system, sound| NotifyBy { bell, system, sound };
    let (first, silent) = (NotificationSettings::at_first(), by(false, NotifyWhen::Never, NoticeSound::None));
    let glass = by(true, NotifyWhen::Always, NoticeSound::Glass);
    let none = || NotificationSettings { finished: None, waiting: None, errors: None, jobs: None, dock_badge: None };
    let steps = [
        (NotificationSettings { jobs: Some(silent.clone()), ..none() }, NotificationSettings { jobs: Some(silent.clone()), ..first.clone() }),
        (none(), NotificationSettings { jobs: Some(silent.clone()), ..first.clone() }),
        (
            NotificationSettings { finished: Some(glass.clone()), dock_badge: Some(false), ..none() },
            NotificationSettings { finished: Some(glass.clone()), jobs: Some(silent.clone()), dock_badge: Some(false), ..first.clone() },
        ),
    ];
    for (set, is) in steps {
        assert_eq!(sets(&mut desk, &mut window, Setting::Notifications(set)), Did);
        assert!(shown(&mut desk, &mut window).contains(&Setting::Notifications(is.clone())), "{is:?}");
    }
    desk.restart(Ends::Killed);
    let (its, waiting, errors) = (&desk.model()[Settings], first.waiting.unwrap(), first.errors.unwrap());
    use NoticeKind as K;
    let reaches = [(K::Finished, &glass), (K::Waiting, &waiting), (K::Error, &errors), (K::Exited, &errors), (K::Job, &silent), (K::Service, &errors), (K::Plugin, &errors), (K::Agent, &errors)];
    reaches.into_iter().for_each(|(kind, by)| assert_eq!(its.notifies(kind), *by, "{kind:?}"));
    assert_eq!(NoticeKind::ALL.len(), reaches.len());
    assert!(its.atlas_notifies());
}

/// Of a single harness goes before that of all, for as long as there is one: also if both say the same, and that of all changes.
#[test]
fn the_rule_for_one_harness_goes_before_that_for_all() {
    use CloseRule::{Always, Auto, Never};
    let (mut desk, mut window) = a_desk();
    let pi: HarnessId = "pi".parse().unwrap();
    let asks = |desk: &Desk| {
        let its = &desk.model()[Settings];
        [
            its.asks_to_close(TabKind::Agent, Some(&pi)),
            its.asks_to_close(TabKind::Agent, Some(&"codex".parse().unwrap())),
            its.asks_to_close(TabKind::Agent, None),
            its.asks_to_close(TabKind::Shell, None),
        ]
    };
    let rule = |rule, harness: Option<&HarnessId>| Setting::CloseConfirm(CloseConfirm { kind: TabKind::Agent, rule, harness: harness.cloned() });
    assert_eq!(asks(&desk), [Auto; 4]);
    let steps = [
        (rule(Always, None), [Always, Always, Always, Auto]),
        (rule(Always, Some(&pi)), [Always, Always, Always, Auto]),
        (rule(Auto, None), [Always, Auto, Auto, Auto]),
        (rule(Never, Some(&pi)), [Never, Auto, Auto, Auto]),
        (rule(Auto, Some(&pi)), [Auto; 4]),
        (rule(Always, None), [Auto, Always, Always, Auto]),
    ];
    for (set, is) in steps {
        assert_eq!(sets(&mut desk, &mut window, set.clone()), Did);
        assert_eq!(asks(&desk), is, "{set:?}");
        assert!(shown(&mut desk, &mut window).contains(&set));
    }
    desk.restart(Ends::Killed);
    assert_eq!(asks(&desk), [Auto, Always, Always, Auto]);
}

/// (A harness that this core has never heard of can have one: another that speaks ACP, or one of a later version.)
#[test]
pub(crate) fn only_so_many_harnesses_have_a_rule_of_their_own() {
    let (mut desk, mut window) = a_desk();
    let rule = |n: usize, rule: &str| of_harness(&format!("h{n}"), rule);
    (0..CLOSE_RULES_MAX).for_each(|n| assert_eq!(sets(&mut desk, &mut window, rule(n, "always")), Did));
    assert_eq!(sets(&mut desk, &mut window, rule(CLOSE_RULES_MAX, "always")), Refused(ErrorCode::TooLarge));
    assert_eq!(sets(&mut desk, &mut window, rule(0, "never")), Did, "one that is there still changes");
    assert_eq!(sets(&mut desk, &mut window, setting("close_confirm", json!({ "kind": "agent", "rule": "never" }))), Did, "and that for all");
    assert_eq!(shown(&mut desk, &mut window).len(), SettingName::ALL.len() - 1 + TabKind::ALL.len() + CLOSE_RULES_MAX);
}

/// One whose rule this core can't read is shown, asks, and has its place among them.
#[test]
fn a_rule_that_cant_be_read_counts_among_them() {
    let (mut desk, mut window) = after_a_later_version(&[("close_rules", json!(["agent", "pi"]), json!("after_a_minute"))]);
    let mut set = |harness: &str| sets(&mut desk, &mut window, of_harness(harness, "never"));
    (1..CLOSE_RULES_MAX).for_each(|n| assert_eq!(set(&format!("h{n}")), Did));
    assert_eq!(["another", "pi", "another"].map(&mut set), [Refused(ErrorCode::TooLarge), Did, Refused(ErrorCode::TooLarge)]);
}

/// (v1 kept 14 points for that. An import can bring them.)
#[test]
fn fourteen_points_in_the_store_mean_the_looks_own_size() {
    let (mut desk, mut window) = after_a_later_version(&[("settings", json!("terminal_text_size"), json!({ "name": "terminal_text_size", "value": 14 }))]);
    assert!(shown(&mut desk, &mut window).contains(&Setting::TerminalTextSize(0)));
    let before = stored(&desk);
    assert_eq!(sets(&mut desk, &mut window, Setting::TerminalTextSize(0)), Did);
    assert_eq!(stored(&desk), before);
}

/// What is left out stays as it is, and how that is in what a later version wrote, nobody here can say.
#[test]
fn a_part_of_the_notices_isnt_put_over_those_of_a_later_version() {
    let (mut desk, mut window) = after_a_later_version(&[("settings", json!("notifications"), json!({ "name": "notifications", "value": { "dock_badge": false, "of_later": true } }))]);
    let before = stored(&desk);
    assert_eq!(sets(&mut desk, &mut window, setting("notifications", json!({}))), Did, "that sets nothing");
    assert_eq!(stored(&desk), before);
    desk.asks(&mut window, SettingSet { setting: setting("notifications", json!({ "dock_badge": true })) });
    let said = format!("{:?}", desk.hears(&mut window));
    assert!(said.contains("CoreOutdated") && said.contains("Update this one, or set all of them."), "{said}");
    assert_eq!(stored(&desk), before);
    let all = others().into_iter().find(|it| it.name() == SettingName::Notifications).unwrap();
    assert_eq!(sets(&mut desk, &mut window, all.clone()), Did);
    assert!(shown(&mut desk, &mut window).contains(&all) && !stored(&desk)[0].2.contains("of_later"));
}

/// A later version wrote it. It counts as not set, but closing asks; it stays as it is until the user decides anew about the same.
#[test]
fn what_a_later_version_set_stays_until_the_user_decides_anew() {
    let later = [
        ("settings", json!("appearance"), json!({ "name": "appearance", "value": "dusk" })),
        ("settings", json!("theme"), json!({ "name": "theme", "value": "aurora" })),
        ("settings", json!("terminal_text_size"), json!({ "name": "terminal_text_size", "value": 40 })),
        ("settings", json!("glow"), json!({ "name": "glow", "value": 7 })),
        ("close_rules", json!(["agent", "pi"]), json!("after_a_minute")),
        ("close_rules", json!(["shell", null]), json!("after_a_minute")),
        ("close_rules", json!(["planet", null]), json!("never")),
    ];
    let (mut desk, mut window) = after_a_later_version(&later);
    let is_there = |desk: &Desk| later.each_ref().map(|(table, key, row)| desk.there.0.borrow().store.get(&(table.to_string(), key.to_string())) == Some(&row.to_string()));
    let all = shown(&mut desk, &mut window);
    for is in [
        setting("appearance", json!("dark")),
        setting("theme", json!("deckhand")),
        setting("terminal_text_size", json!(0)),
        setting("close_confirm", json!({ "kind": "agent", "rule": "auto" })),
        setting("close_confirm", json!({ "kind": "agent", "rule": "always", "harness": "pi" })),
        setting("close_confirm", json!({ "kind": "shell", "rule": "always" })),
    ] {
        assert!(all.contains(&is), "{is:?} in {all:?}");
    }
    assert_eq!(is_there(&desk), [true; 7]);
    // (also if they choose just what counts in the meantime)
    let same = [setting("appearance", json!("dark")), setting("theme", json!("deckhand")), Setting::TerminalTextSize(0), setting("close_confirm", json!({ "kind": "shell", "rule": "always" }))];
    for set in same {
        assert_eq!(sets(&mut desk, &mut window, set.clone()), Did, "{set:?}");
    }
    assert_eq!(is_there(&desk), [false, false, false, true, true, false, true]);
    desk.restart(Ends::Killed);
    assert_eq!((desk.model()[Settings].colours(), desk.model()[Settings].asks_to_close(TabKind::Shell, None)), (("deckhand", false), CloseRule::Always));
}

/// Whoever says that they are in front is, as long as they aren't hidden, and each speaks only for their own client.
#[test]
fn everybody_above_hears_which_client_is_in_front() {
    let (mut desk, window) = a_desk();
    let browser = desk.browser();
    for (who, focused, hidden, front) in [(&window, true, false, true), (&browser, true, true, false), (&browser, true, false, true), (&window, false, false, false)] {
        all_news(&mut desk);
        desk.says(who, &ClientMessage::Facts(Facts { focused, hidden, usage_visible: None, light: None, scale: None, fps: None }));
        let front_news: Vec<_> = all_news(&mut desk).into_iter().filter(|it| it.starts_with("Front")).collect();
        assert_eq!(front_news, [format!("Front {{ link: {:?}, front: {front} }}", who.link)]);
    }
}

/// v1's `appearance_resolution`. One of all who look says what the system is, since a terminal has the same colours for each of them:
/// this machine's window.
#[test]
fn with_the_system_it_is_as_light_as_this_machines_window_says() {
    let (mut desk, mut window) = a_desk();
    let browser = desk.browser();
    let light = |desk: &Desk| desk.model()[Settings].colours().1;
    let appears = |desk: &mut Desk, window: &mut Someone, is: &str| assert_eq!(sets(desk, window, setting("appearance", json!(is))), Did);
    // (a new Deckhand is dark whatever the system is, and as long as nobody has said what that is)
    appears(&mut desk, &mut window, "system");
    assert!(!light(&desk));
    news(&mut desk);
    says(&mut desk, &browser, true);
    assert_eq!((light(&desk), news(&mut desk)), (false, vec![]), "a browser is somewhere else");
    says(&mut desk, &window, true);
    assert_eq!((light(&desk), news(&mut desk)), (true, vec!["Colours".to_string()]));
    let before = stored(&desk);
    says(&mut desk, &window, true);
    says(&mut desk, &browser, false);
    assert_eq!((light(&desk), stored(&desk), news(&mut desk)), (true, before, vec![]));
    // A core without a window goes on with that.
    desk.restart(Ends::Killed);
    assert!(light(&desk));
    let mut window = desk.window();
    // Dark is dark on a light system, too. What the system is meanwhile counts later.
    appears(&mut desk, &mut window, "dark");
    assert_eq!((light(&desk), news(&mut desk)), (false, vec!["Set(Appearance)".into(), "Colours".into()]));
    says(&mut desk, &window, false);
    assert_eq!((light(&desk), news(&mut desk)), (false, vec![]));
    appears(&mut desk, &mut window, "light");
    assert!(light(&desk));
    news(&mut desk);
    appears(&mut desk, &mut window, "system");
    assert_eq!((light(&desk), news(&mut desk)), (false, vec!["Set(Appearance)".into(), "Colours".into()]));
}

/// What it says now goes before what this core can't read, and takes its place.
#[test]
fn whether_the_system_is_light_now_goes_before_what_a_later_version_wrote() {
    for light in [true, false] {
        let (mut desk, mut window) = after_a_later_version(&[("system_light", json!(null), json!("dusk"))]);
        assert_eq!(sets(&mut desk, &mut window, setting("appearance", json!("system"))), Did);
        says(&mut desk, &window, light);
        assert_eq!(desk.model()[Settings].colours().1, light);
        assert!(stored(&desk).contains(&("system_light".into(), "null".into(), light.to_string())), "{light}: {:?}", stored(&desk));
    }
}

/// What is done only while somebody sees it on this machine goes by this. A page elsewhere, or whoever has no page, starts nothing here.
#[test]
fn only_this_machines_window_says_what_it_shows() {
    let (mut desk, window) = a_desk();
    let others = [desk.browser(), desk.pairs(a_machine()).unwrap(), desk.program(for_script())];
    heard(&mut desk);
    let mut says = |who: &Someone, hidden, usage_visible| {
        desk.says(who, &ClientMessage::Facts(Facts { focused: true, hidden, usage_visible, light: None, scale: None, fps: None }));
        heard(&mut desk).into_iter().filter(|it| it.starts_with("Window")).collect::<Vec<_>>()
    };
    for who in &others {
        assert_eq!(says(who, false, Some(true)), [""; 0], "{:?}", who.welcome.caller);
    }
    for (hidden, usage, shows_usage) in [(false, Some(true), true), (true, Some(true), true), (false, Some(false), false), (false, None, false)] {
        assert_eq!(says(&window, hidden, usage), [format!("Window {{ link: {:?}, hidden: {hidden}, shows_usage: {shows_usage} }}", window.link)]);
    }
}

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::CLOSE_RULES_MAX => only_so_many_harnesses_have_a_rule_of_their_own,
        W::CONTROL_TOKENS_MAX => control::only_so_many_control_tokens_are_good_at_once,
    }
};
