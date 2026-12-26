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

#[cfg(test)]
pub(crate) mod proofs;

use std::collections::BTreeMap;

use deckhand_protocol::{
    authority::{Is, Target},
    command::desk::{Done, NoticeKind, SettingSet},
    error::{ErrorCode, Refusal},
    policy::{Level, Reach},
    settings::{Appearance, CloseConfirm, CloseRule, NotificationSettings, NotifyBy, Setting, SettingName, Settings as Values, TabKind, TextSize},
    text::{HarnessId, Line},
    view::{PolicyView, SettingsView, WebView},
};

use crate::{
    engine::{
        Cx, Outcome,
        command::{Handle, stubs},
    },
    limits::CLOSE_RULES_MAX,
    model::{Domain, Model, rows::state},
    views::See,
};

/// The looks that Deckhand is shipped with. The first is that of whoever chose none. One that the user made has the name of the one
/// whose place it takes.
pub const LOOKS: [&str; 4] = ["deckhand", "standard", "warm", "ghostty"];
/// In points.
const TERMINAL_TEXT: std::ops::RangeInclusive<u16> = 9..=28;

/// Of the tabs of a kind, or only of the agents of one harness.
type Closes = (TabKind, Option<HarnessId>);
state! {
    pub struct Settings {
        /// All but the rules for closing: there are several of those.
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
}
impl Domain for Settings {
    fn check(model: &Model) {
        let of_one_harness = model.settings.closing.iter().filter(|((_, harness), _)| harness.is_some()).count();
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
/// The setting as it is kept, if it can be.
fn fitting(setting: Setting) -> Result<Setting, Refusal> {
    let refuse = |why: String| Err(Refusal::new(ErrorCode::BadArguments, why));
    match setting {
        Setting::Theme(name) => match look(name.as_str()) {
            Some(look) => Ok(Setting::Theme(Line::cleaned(look))),
            None => refuse(format!("There is no look {name}. These are there: {}.", LOOKS.join(", "))),
        },
        Setting::TerminalTextSize(points) if points != 0 && !TERMINAL_TEXT.contains(&points) => {
            refuse(format!("{points} points can't be read, or don't fit. It is 0 for the look's own size, or {} to {}.", TERMINAL_TEXT.start(), TERMINAL_TEXT.end()))
        }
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
impl Settings {
    /// What counts now. (There isn't one rule for closing: `rule`.)
    fn now(&self, name: SettingName) -> Option<Setting> {
        let at_first = at_first(name)?;
        let set = self.set.get(&name).filter(|set| set.name() == name).and_then(|set| fitting(set.clone()).ok());
        Some(match (at_first, set) {
            (Setting::Notifications(at_first), Some(Setting::Notifications(set))) => Setting::Notifications(over(at_first, set)),
            (at_first, set) => set.unwrap_or(at_first),
        })
    }
    /// The rule that there is for just this. One that this core can't read is the strictest.
    fn rule(&self, of: &Closes) -> Option<CloseRule> {
        let unread = || self.closing.unread().any(|it| it == *of).then_some(CloseRule::Always);
        self.closing.get(of).copied().or_else(unread)
    }
    /// Whether that changed anything.
    fn choose(&mut self, setting: Setting) -> Result<bool, Refusal> {
        let name = setting.name();
        let setting = match (self.now(name), fitting(setting)?) {
            (_, Setting::CloseConfirm(it)) => return self.choose_rule(it),
            (Some(Setting::Notifications(now)), Setting::Notifications(set)) => Setting::Notifications(over(now, set)),
            (_, setting) => setting,
        };
        // (what a later version wrote there goes: the user has decided anew)
        if self.now(name).as_ref() == Some(&setting) && !self.set.unread().any(|it| it == name) {
            return Ok(false);
        }
        self.set.let_go_of(|it| it == Some(&name));
        self.set.insert(name, setting);
        Ok(true)
    }
    fn choose_rule(&mut self, CloseConfirm { kind, rule, harness }: CloseConfirm) -> Result<bool, Refusal> {
        let of = (kind, harness);
        // (one harness has a rule of its own or it hasn't: without one it goes by that for all, which can change)
        let now = self.rule(&of).or(of.1.is_none().then_some(CloseRule::Auto));
        if now == Some(rule) && !self.closing.unread().any(|it| it == of) {
            return Ok(false);
        }
        if now.is_none() && self.closing.iter().filter(|((_, harness), _)| harness.is_some()).count() >= CLOSE_RULES_MAX {
            return Err(Refusal::new(ErrorCode::TooLarge, format!("There are rules for {CLOSE_RULES_MAX} harnesses already, and no more.")));
        }
        self.closing.let_go_of(|it| it == Some(&of));
        self.closing.insert(of, rule);
        Ok(true)
    }
    fn is_system_light(&self) -> bool {
        self.system_light.get(&()).copied().unwrap_or(false)
    }
    /// All of them, for whoever looks: those for closing, too, one for each kind of tab and then those of one harness.
    fn all(&self) -> Vec<Setting> {
        let of_all = TabKind::ALL.iter().map(|kind| (*kind, None));
        let of_one = self.closing.iter().map(|(of, _)| of.clone()).chain(self.closing.unread()).filter(|(_, harness)| harness.is_some());
        let closing = of_all.chain(of_one).map(|of| {
            let rule = self.rule(&of).unwrap_or(CloseRule::Auto);
            Setting::CloseConfirm(CloseConfirm { kind: of.0, rule, harness: of.1 })
        });
        SettingName::ALL.iter().filter_map(|name| self.now(*name)).chain(closing).collect()
    }

    // ---- for those who go by them

    /// Whether what runs goes on when Deckhand quits. It does until the user says otherwise.
    pub fn keeps_sessions(&self) -> bool {
        now!(self, KeepSessions)
    }
    /// How Deckhand looks: one of `LOOKS`, and whether it is light.
    pub fn colours(&self) -> (&'static str, bool) {
        let light = match now!(self, Appearance) {
            Appearance::System => self.is_system_light(),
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
    /// Whether what Atlas has to say may be one of the system's notices, while Deckhand isn't in front.
    pub fn atlas_notifies(&self) -> bool {
        now!(self, AtlasNotifications)
    }
}
/// Whether temporary and missing folders are left out of the list of projects, and the others nested.
pub fn tidies_projects(model: &Model) -> bool {
    now!(model.settings, TidyProjects)
}

/// The system is light or dark, as this machine's window says.
pub fn system_is(cx: &mut Cx<'_>, light: bool) {
    let its = &mut cx.model.settings;
    let before = its.colours();
    if its.is_system_light() != light {
        its.system_light.insert((), light);
        tell_colours(cx, before);
    }
}
fn tell_colours(cx: &mut Cx<'_>, before: (&str, bool)) {
    if cx.model.settings.colours() != before {
        cx.tell(News::Colours);
    }
}

impl Handle for SettingSet {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::setting(self.setting.name())))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (name, before) = (self.setting.name(), cx.model.settings.colours());
        if cx.model.settings.choose(self.setting)? {
            cx.tell(News::Set(name));
            tell_colours(cx, before);
        }
        Ok(Done {}.into())
    }
}

/// Each part is whose it is: they fill it in (`tables::views!`), and until then it is empty.
pub fn settings(see: &See<'_>) -> SettingsView {
    SettingsView {
        settings: Values(see.model.settings.all()),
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
        job_pi: None,
        choices_problem: None,
    }
}

stubs! {
    desk: TokenCopyControl;
}
