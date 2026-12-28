//! What the user set, and what counts as long as they haven't: v1's values.
//!
//! | Who | Asks |
//! |---|---|
//! | `terminal` | `keeps_sessions`, `colours` |
//! | `workspace` | `tidies_projects` |
//! | whoever closes a tab | `asks_to_close` |
//! | whoever brings a notice to the user | `notifies`, and of Atlas's own messages `atlas_notifies` |
//!
//! They hear `News`. How a client looks is the client's own matter: it goes by the view.
//!
//! What this core can't read, or wouldn't take, counts as not set. Only a rule for closing asks then: it was there for something.

mod control;
#[cfg(test)]
pub(crate) mod proofs;

use std::{collections::BTreeMap, time::Duration};

use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::desk::{Done, NoticeKind, SettingSet},
    error::{ErrorCode, Refusal},
    message::Facts,
    policy::{Level, Reach},
    settings::{Appearance, CloseConfirm, CloseRule, NotificationSettings, NotifyBy, Setting, SettingName, Settings as Values, TabKind, TextSize, UiLook},
    text::{HarnessId, Line},
    view::{PolicyView, SettingsView, ViewName, Views, WebView},
};
use serde::de::DeserializeOwned;

use crate::{
    engine::{
        Cx, Handle, LinkId, Outcome,
        above::{self, ForEngine},
        command::commands,
    },
    limits::CLOSE_RULES_MAX,
    model::{
        Domain, Model,
        rows::{Kept, Unread, state},
    },
    views::See,
};

/// The looks that Deckhand is shipped with. The first is that of whoever chose none. One that the user made has the name of the one
/// whose place it takes.
pub const LOOKS: [&str; 4] = ["deckhand", "standard", "warm", "ghostty"];
const A_PART: &str = "A newer Deckhand set your notifications. Update this one, or set all of them.";
/// In points.
const TERMINAL_TEXT: std::ops::RangeInclusive<u16> = 9..=28;
/// A week at most.
const SUBAGENT_HOURS: std::ops::RangeInclusive<u16> = 1..=168;

/// Of the tabs of a kind, or only of the agents of one harness.
type Closes = (TabKind, Option<HarnessId>);
state! {
    pub struct Settings {
        /// All but the rules for closing: there are several of those.
        look: Kept<(), UiLook> = "ui_look",
        set: Kept<SettingName, Setting> = "settings",
        closing: Kept<Closes, CloseRule> = "close_rules",
        /// Whether the system is light, as this machine's window said last. A core without one goes on with that.
        system_light: Kept<(), bool> = "system_light",
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// This one is another now.
    Set(SettingName),
    /// So are the `colours`, by a setting or since the system went light or dark.
    Colours,
    /// The user is at this client now, with their keyboard, or isn't any more.
    Front { link: LinkId, front: bool },
    /// What this machine's own window says of itself, each time that it does. (Whoever is elsewhere doesn't count: it is for what is done
    /// only while somebody can see it here.)
    Window { link: LinkId, hidden: bool, shows_usage: bool },
}
impl Domain for Settings {
    const FOR_ENGINE: ForEngine = ForEngine::Keeping(FOR_ENGINE);
    commands! { SettingSet TokenCopyControl }
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) {
        if view == ViewName::Settings {
            into.settings = Some(settings(see));
        }
    }
    fn check(model: &Model) {
        let of_one_harness = model[Settings].of_one_harness().count();
        assert!(of_one_harness <= CLOSE_RULES_MAX, "{of_one_harness} rules for closing are of one harness");
    }
}

/// As v1 begins.
fn at_first(name: SettingName) -> Option<Setting> {
    use SettingName as N;
    Some(match name {
        N::Theme => Setting::Theme(Line::cleaned(LOOKS[0])),
        N::Appearance => Setting::Appearance(Appearance::Dark),
        N::TextSize => Setting::TextSize(TextSize::Default),
        N::TerminalTextSize => Setting::TerminalTextSize(0),
        N::ReduceMotion => Setting::ReduceMotion(false),
        N::DimPanes => Setting::DimPanes(true),
        N::KeepSessions => Setting::KeepSessions(true),
        N::TidyProjects => Setting::TidyProjects(true),
        N::AtlasNotifications => Setting::AtlasNotifications(true),
        N::Notifications => Setting::Notifications(NotificationSettings::at_first()),
        N::StallMinutes => Setting::StallMinutes(15),
        N::SubagentHours => Setting::SubagentHours(6),
        N::CloseConfirm => return None,
    })
}
/// The look of this name. Older versions called two of them otherwise.
fn look(name: &str) -> Option<&'static str> {
    let name = match name {
        "graphite" => "standard",
        "study06" => "deckhand",
        name => name,
    };
    LOOKS.into_iter().find(|look| *look == name)
}
/// The setting as it counts, if it can.
fn fitting(setting: Setting) -> Result<Setting, Refusal> {
    let refuse = |why: String| Err(Refusal::new(ErrorCode::BadArguments, why));
    match setting {
        Setting::Theme(name) => match look(name.as_str()) {
            Some(look) => Ok(Setting::Theme(Line::cleaned(look))),
            None => refuse(format!("There is no look {name}. These are there: {}.", LOOKS.join(", "))),
        },
        Setting::TerminalTextSize(14) => Ok(Setting::TerminalTextSize(0)), // (each look's own size)
        Setting::TerminalTextSize(points) if points != 0 && !TERMINAL_TEXT.contains(&points) => {
            refuse(format!("{points} points can't be read, or don't fit. It is 0 for the look's own size, or {} to {}.", TERMINAL_TEXT.start(), TERMINAL_TEXT.end()))
        }
        Setting::StallMinutes(minutes) if !(1..=1440).contains(&minutes) => refuse(format!("{minutes} minutes can't be. It is 1 to 1440.")),
        Setting::SubagentHours(hours) if !SUBAGENT_HOURS.contains(&hours) => refuse(format!("It is {} to {} hours.", SUBAGENT_HOURS.start(), SUBAGENT_HOURS.end())),
        Setting::Notifications(set) => Ok(Setting::Notifications(over(NotificationSettings::at_first(), set))),
        fits => Ok(fits),
    }
}
/// What is left out of `set` stays as it is.
fn over(now: NotificationSettings, set: NotificationSettings) -> NotificationSettings {
    NotificationSettings {
        finished: set.finished.or(now.finished),
        waiting: set.waiting.or(now.waiting),
        errors: set.errors.or(now.errors),
        jobs: set.jobs.or(now.jobs),
        dock_badge: set.dock_badge.or(now.dock_badge),
    }
}

/// The value of one.
macro_rules! now {
    ($its:expr, $name:ident) => {
        match $its.now(SettingName::$name) {
            Some(Setting::$name(it)) => it,
            other => unreachable!("`now` gives the one that it was asked for: {other:?}"),
        }
    };
}
/// It is this from now on. What was `there` goes, also if this core can't use it. Whether that changed anything.
fn put<K: Ord + Clone + DeserializeOwned, V: Clone + PartialEq>(table: &mut Kept<K, V>, key: K, there: Option<Result<V, Unread>>, at_first: Option<V>, value: V) -> bool {
    let is_so = there.or(at_first.map(Ok)) == Some(Ok(value.clone()));
    if !is_so {
        table.let_go_of(|it| it == Some(&key));
        table.insert(key, value);
    }
    !is_so
}
impl Settings {
    /// What there is in the store. What isn't `fitting` is as good as unread.
    fn stored(&self, name: SettingName) -> Option<Result<Setting, Unread>> {
        let usable = |set: &Setting| fitting(set.clone()).ok().filter(|set| set.name() == name).ok_or(Unread);
        Some(self.set.find(&name)?.and_then(usable))
    }
    /// What counts now. (There isn't one rule for closing: `rule`.)
    fn now(&self, name: SettingName) -> Option<Setting> {
        at_first(name).map(|at_first| self.stored(name).and_then(Result::ok).unwrap_or(at_first))
    }
    /// The rule that there is for just this. One that this core can't read is the strictest.
    fn rule(&self, of: &Closes) -> Option<CloseRule> {
        self.closing.find(of).map(|rule| rule.copied().unwrap_or(CloseRule::Always))
    }
    /// What has a rule that is only of one harness, also if this core can't read that.
    fn of_one_harness(&self) -> impl Iterator<Item = Closes> {
        self.closing.iter().map(|(of, _)| of.clone()).chain(self.closing.unread()).filter(|(_, harness)| harness.is_some())
    }
    /// Whether that changed anything.
    fn choose(&mut self, setting: Setting) -> Result<bool, Refusal> {
        let name = setting.name();
        let there = self.stored(name);
        let setting = match setting {
            Setting::CloseConfirm(it) => return self.choose_rule(it),
            Setting::Notifications(set) => {
                let named = [set.finished.is_some(), set.waiting.is_some(), set.errors.is_some(), set.jobs.is_some(), set.dock_badge.is_some()];
                match &there {
                    Some(Err(Unread)) if named == [false; 5] => return Ok(false),
                    Some(Err(Unread)) if named != [true; 5] => return Err(Refusal::new(ErrorCode::CoreOutdated, A_PART)),
                    Some(Ok(Setting::Notifications(now))) => Setting::Notifications(over(now.clone(), set)),
                    _ => fitting(Setting::Notifications(set))?,
                }
            }
            setting => fitting(setting)?,
        };
        Ok(put(&mut self.set, name, there, at_first(name), setting))
    }
    fn choose_rule(&mut self, CloseConfirm { kind, rule, harness }: CloseConfirm) -> Result<bool, Refusal> {
        let of = (kind, harness);
        let there = self.closing.find(&of).map(|rule| rule.copied());
        if there.is_none() && of.1.is_some() && self.of_one_harness().count() >= CLOSE_RULES_MAX {
            return Err(Refusal::new(ErrorCode::TooLarge, format!("There are rules for {CLOSE_RULES_MAX} harnesses already, and no more.")));
        }
        // (one harness has a rule of its own or it hasn't: without one it goes by that for all, which can change)
        let at_first = of.1.is_none().then_some(CloseRule::Auto);
        Ok(put(&mut self.closing, of, there, at_first, rule))
    }
    /// All of them, for whoever looks: those for closing, too, one for each kind of tab and then those of one harness.
    fn all(&self) -> Vec<Setting> {
        let of_all = TabKind::ALL.iter().map(|kind| (*kind, None));
        let closing = of_all.chain(self.of_one_harness()).map(|of| {
            let rule = self.rule(&of).unwrap_or(CloseRule::Auto);
            Setting::CloseConfirm(CloseConfirm { kind: of.0, rule, harness: of.1 })
        });
        SettingName::ALL.iter().filter_map(|name| self.now(*name)).chain(closing).collect()
    }

    // ---- for those who go by them

    /// The pinned choices. Plugins filters unavailable packages when building the view.
    pub fn ui_look(&self) -> UiLook {
        self.look.get(&()).cloned().unwrap_or_default()
    }
    /// Only after the plugins domain has checked the window, approval and package.
    pub fn set_ui_look(&mut self, look: UiLook) {
        assert!(look.reset_epoch >= self.ui_look().reset_epoch);
        self.look.let_go_of(|_| true);
        self.look.insert((), look);
    }
    /// Whether what runs goes on when Deckhand quits. It does until the user says otherwise.
    pub fn keeps_sessions(&self) -> bool {
        now!(self, KeepSessions)
    }
    /// How Deckhand looks: one of `LOOKS`, and whether it is light.
    pub fn colours(&self) -> (&'static str, bool) {
        let light = match now!(self, Appearance) {
            Appearance::System => self.system_light.get(&()).copied().unwrap_or(false),
            appearance => appearance == Appearance::Light,
        };
        (look(now!(self, Theme).as_str()).expect("`now` gives none that isn't there"), light)
    }
    /// When closing a tab of this kind asks. `harness`: that of its agent.
    pub fn asks_to_close(&self, kind: TabKind, harness: Option<&HarnessId>) -> CloseRule {
        let of_its_own = harness.and_then(|harness| self.rule(&(kind, Some(harness.clone()))));
        of_its_own.or_else(|| self.rule(&(kind, None))).unwrap_or(CloseRule::Auto)
    }
    /// How a notice of this kind reaches the user.
    pub fn notifies(&self, kind: NoticeKind) -> NotifyBy {
        use NoticeKind as K;
        let it = now!(self, Notifications);
        let by = match kind {
            K::Finished => it.finished,
            K::Waiting => it.waiting,
            // (what went wrong, or ended by itself)
            K::Error | K::Exited | K::Service | K::Plugin | K::Agent => it.errors,
            K::Job => it.jobs,
        };
        by.expect("`now` leaves none out")
    }
    /// So long an agent that another one started may be at work, if its profile doesn't say.
    pub fn subagents_work(&self) -> Duration {
        Duration::from_secs(3600 * u64::from(now!(self, SubagentHours)))
    }
    /// Whether what Atlas has to say may be one of the system's notices, while Deckhand isn't in front.
    pub fn atlas_notifies(&self) -> bool {
        now!(self, AtlasNotifications)
    }
}
/// So long nothing happens in something before it stands still.
pub fn stands_still_after(model: &Model) -> Duration {
    Duration::from_secs(60 * u64::from(now!(model[Settings], StallMinutes)))
}
/// What it does for the engine.
pub const FOR_ENGINE: above::Keeping = above::Keeping { keeps_sessions: |model| model[Settings].keeps_sessions(), facts };
/// Whether temporary and missing folders are left out of the list of projects, and the others nested.
pub fn tidies_projects(model: &Model) -> bool {
    now!(model[Settings], TidyProjects)
}

/// The system is light or dark, as this machine's window says.
pub fn system_is(cx: &mut Cx<'_>, light: bool) {
    let its = &mut cx.model[Settings];
    let (before, there) = (its.colours(), its.system_light.find(&()).map(|light| light.copied()));
    if put(&mut its.system_light, (), there, Some(false), light) {
        tell_colours(cx, before);
    }
}
/// What only a client knows of itself.
fn facts(cx: &mut Cx<'_>, link: LinkId, it: Facts) {
    cx.tell(News::Front { link, front: it.focused && !it.hidden });
    if *cx.caller != (Caller::UserHere {}) {
        return;
    }
    cx.tell(News::Window { link, hidden: it.hidden, shows_usage: it.usage_visible == Some(true) });
    // (a terminal has the same colours for all who look. So one of them says what the system is: this machine's own window)
    if let Some(light) = it.light {
        system_is(cx, light);
    }
}
fn tell_colours(cx: &mut Cx<'_>, before: (&str, bool)) {
    if cx.model[Settings].colours() != before {
        cx.tell(News::Colours);
    }
}

impl Handle<Settings> for SettingSet {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::setting(self.setting.name())))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (name, before) = (self.setting.name(), cx.model[Settings].colours());
        if cx.model[Settings].choose(self.setting)? {
            cx.tell(News::Set(name));
            tell_colours(cx, before);
        }
        Ok(Done {}.into())
    }
}

/// Each part is whose it is: they fill it in (`tables::views!`), and until then it is empty.
pub fn settings(see: &See<'_>) -> SettingsView {
    SettingsView {
        settings: Values(see.model[Settings].all()),
        ui_look: None,
        policy: PolicyView { level: Level::Strict, names: BTreeMap::new(), within: vec![], unread: vec![], set: None },
        accounts: vec![],
        choices: vec![],
        folders: vec![],
        extensions: vec![],
        usage_sources: vec![],
        web: WebView { on: false, listening: false, browsers: vec![], listen: None, address: None, pairing: None, problem: None },
        reachable: false,
        machines_on: false,
        memory_on: false,
        memory_days: 0,
        memory_links: vec![],
        plugins_on: false,
        plugins_paused: false,
        plugins_hide_rows: false,
        remote_panels: vec![],
        setup_done: false,
        setup: None,
        job_pi: None,
        choices_problem: None,
    }
}
