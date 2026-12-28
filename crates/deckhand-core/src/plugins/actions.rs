//! A card and a panel dispatch the same action. No action ever executes a user command.
use super::{Plugins, Run, bad, current, manifest, stale, store, worker};
use crate::{
    engine::{Cx, GivenUp, Handle, LinkId, Outcome, Step, links, on},
    limits::{PLUGIN_ACTIONS_MAX, PLUGIN_CHOICES_MAX, PLUGIN_GESTURE_MS, PLUGIN_PROMPT_MS_MAX},
    model::Model,
    sessions, tabhost,
    views::See,
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        automation::{PluginAction, PluginOpen, PluginOpenReply, PluginOpened, PluginPrompt, PluginPromptAnswer, PluginPromptReply, PluginRegisterAction, PromptKind},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    id::AskId,
    message::{Happened, PluginActionEvent},
    plugin::{ManifestAction, PluginCapability},
    policy::Reach,
    table::Table,
    text::{Line, Wall},
    view::{AskRow, Asked, AskedByPlugin},
};
use std::time::Duration;

pub(super) fn has(model: &Model, run: &Run, id: &Line) -> bool {
    let state = &model[Plugins];
    let declared = state.records.get(&run.plugin).and_then(|r| r.approved.as_ref()).and_then(|a| a.version.manifest.spec.actions.as_ref());
    declared.into_iter().chain(state.actions.get(run)).flatten().any(|a| &a.id == id)
}
impl Handle<Plugins> for PluginRegisterAction {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let run = worker::caller(cx)?;
        if !manifest::name(self.action.as_str()) || !(1..=80).contains(&self.title.as_str().len()) || self.subtitle.as_ref().is_some_and(|s| s.as_str().len() > 120) {
            return Err(bad("Invalid action name or label."));
        }
        let state = &mut cx.model[Plugins];
        let declared = state.records.get(&run.plugin).unwrap().approved.as_ref().unwrap().version.manifest.spec.actions.as_deref().unwrap_or_default();
        if declared.iter().any(|a| a.id == self.action) {
            return Err(bad("The manifest already has this action."));
        }
        let mut actions = state.actions.remove(&run).unwrap_or_default();
        actions.retain(|a| a.id != self.action);
        if actions.len() + declared.len() >= PLUGIN_ACTIONS_MAX {
            return Err(Refusal::new(ErrorCode::TooLarge, "Too many plugin actions."));
        }
        actions.push(ManifestAction { id: self.action, title: self.title, subtitle: self.subtitle, handler: None, shortcut: None });
        state.actions.insert(run, actions);
        Ok(Done {}.into())
    }
}
fn dispatch(cx: &mut Cx<'_>, run: Run, event: PluginActionEvent) -> Result<(), Refusal> {
    let host = worker::active(cx, &run).ok_or_else(stale)?;
    if !cx.model.engine.links().any(|(_, link)| matches!(&link.caller,Some(Caller::Plugin{plugin}) if *plugin==run.plugin)) {
        return Err(Refusal::new(ErrorCode::NotNow, "The worker is not connected."));
    }
    if !has(cx.model, &run, &event.action) {
        return Err(Refusal::new(ErrorCode::NotFound, "Unknown plugin action."));
    }
    cx.private_event(host.credential, Happened::PluginAction(event));
    if matches!(cx.caller, Caller::UserHere {}) {
        let at = cx.now().mono;
        cx.model[Plugins].gestures.insert(run.clone(), at);
    }
    worker::used(cx, &run, false);
    Ok(())
}
impl Handle<Plugins> for PluginAction {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let run = current(cx.model, &self.plugin).filter(|r| r.package == self.package).ok_or_else(stale)?;
        if matches!(cx.caller, Caller::UserHere {}) {
            super::look::window(cx)?;
            if self.generation.map(|n| n.get()) != Some(run.generation) {
                return Err(stale());
            }
        } else if self.generation.is_some() || matches!(cx.caller, Caller::Plugin { .. }) && worker::caller(cx)? != run {
            return Err(stale());
        }
        if self.session.is_some_and(|s| !sessions::may_see_session(&cx.see(), s)) {
            return Err(Refusal::new(ErrorCode::NotFound, "No such session."));
        }
        let may = &cx.model[Plugins].records.get(&self.plugin).unwrap().approved.as_ref().unwrap().version.manifest.spec.capabilities;
        if self.action.as_str() == "store" && !has(cx.model, &run, &self.action) {
            // A panel without a worker uses its host-stamped plugin and hash, never an argument namespace.
            if !matches!(cx.caller, Caller::UserHere {}) || !may.contains(&PluginCapability::Display) {
                return Err(stale());
            }
            let query = self.args.ok_or_else(stale)?.read().map_err(|_| bad("Invalid store action."))?;
            store::access(cx, &run, query)?;
        } else {
            let reads = !matches!(cx.caller, Caller::Plugin { .. }) || may.contains(&PluginCapability::ReadState);
            let project = self.session.filter(|_| reads).and_then(|s| sessions::project_of(cx.model, s));
            dispatch(cx, run, PluginActionEvent { plugin: self.plugin, action: self.action, args: self.args, session: self.session, project })?;
        }
        Ok(Done {}.into())
    }
}
impl Handle<Plugins> for PluginOpen {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::OwnSession, Is::Extent { wide: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PluginOpenReply> {
        let row = cx.model[Plugins].records.get(&self.plugin).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Unknown plugin."))?;
        let details = |why: Option<&str>| Ok(PluginOpenReply { opened: PluginOpened::Details, tab: None, note: why.map(Line::cleaned) }.into());
        let Some(run) = current(cx.model, &self.plugin) else {
            return details(Some("The plugin is not running."));
        };
        let spec = &row.approved.as_ref().unwrap().version.manifest.spec;
        let open = spec.open.as_ref().map_or("details", Line::as_str);
        if let Some(action) = open.strip_prefix("action:") {
            let event = PluginActionEvent { plugin: self.plugin, action: Line::cleaned(action), args: None, session: sessions::desk(&cx.see()).and_then(|v| v.session), project: None };
            if dispatch(cx, run, event).is_err() {
                return details(Some("The plugin action is unavailable."));
            }
            return Ok(PluginOpenReply { opened: PluginOpened::Action, tab: None, note: None }.into());
        }
        if let Some(url) = open.strip_prefix("url:")
            && manifest::open(open)
        {
            let (url, name) = (url.to_owned(), spec.name.clone());
            let tab = tabhost::plugin_page(cx, self.plugin, &url, name.as_str())?;
            return Ok(PluginOpenReply { opened: PluginOpened::Page, tab: Some(tab), note: None }.into());
        }
        details((open != "details").then_some("This target is unavailable."))
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Prompt {
    pub run: Run,
    window: LinkId,
    until: Moment,
    row: AskRow,
}
pub fn in_confirmations(see: &See<'_>, rows: &mut Table<AskId, AskRow>) {
    if matches!(see.who, Caller::UserHere {})
        && let Some(p) = see.model[Plugins].prompt.get(&())
    {
        rows.0.insert(p.row.ask, p.row.clone());
    }
}
impl Handle<Plugins> for PluginPrompt {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PluginPromptAnswer> {
        let run = worker::caller(cx)?;
        let window = cx.model.engine.window().ok_or_else(no_window)?;
        let state = &cx.model[Plugins];
        if state.prompt.get(&()).is_some() {
            return Err(Refusal::new(ErrorCode::Busy, "A plugin question is already open."));
        }
        let now = cx.now();
        if !state.gestures.get(&run).is_some_and(|at| now.mono.since(*at) <= Duration::from_millis(PLUGIN_GESTURE_MS.into())) {
            return Err(Refusal::new(ErrorCode::NotNow, "The user must first invoke a plugin action."));
        }
        let choices = self.items.as_deref().unwrap_or_default();
        if self.question.as_str().is_empty()
            || match self.kind {
                PromptKind::Choice => !(1..=PLUGIN_CHOICES_MAX).contains(&choices.len()) || choices.iter().any(|s| s.as_str().is_empty()),
                _ => !choices.is_empty(),
            }
        {
            return Err(bad("A choice needs 1–64 items."));
        }
        let ms = self.timeout_ms.filter(|n| *n > 0).unwrap_or(30_000).min(PLUGIN_PROMPT_MS_MAX);
        let timeout = Duration::from_millis(ms.into());
        let ask = cx.new_id();
        let asked = Asked::Plugin(AskedByPlugin { plugin: run.plugin.clone(), question: self.question, wants: self.kind, items: self.items, placeholder: self.placeholder });
        let row = AskRow { ask, asked, by: cx.caller.clone(), at: now.wall, until: Some(Wall::at(now.wall.ms() + i64::from(ms))), tab: None, session: None, project: None };
        cx.model[Plugins].prompt.insert((), Prompt { window, run: run.clone(), until: now.mono.after(timeout), row });
        cx.wait(on::word(timeout), Answer { run, ask })
    }
}
fn no_window() -> Refusal {
    Refusal::new(ErrorCode::NoWindow, "The window is not here.")
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &crate::model::News) {
    let Some(p) = cx.model[Plugins].prompt.get(&()) else {
        return;
    };
    let gone = matches!(news.of(),Some(links::News::Went(window)) if p.window==*window);
    if gone || matches!(news.of(),Some(super::News::Stopped(run)) if *run==p.run) {
        let ask = p.row.ask;
        cx.model[Plugins].prompt.remove(&());
        let why = if gone { no_window() } else { stale() };
        cx.end_with::<Answer>(&why, |a| a.ask == ask);
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Answer {
    run: Run,
    ask: AskId,
}
impl Step for Answer {
    type Came = PluginPromptAnswer;
    type Reply = PluginPromptAnswer;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply> {
        let answer = came?;
        if worker::caller(cx)? != self.run {
            return Err(stale());
        }
        Ok(answer.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        cx.model[Plugins].prompt.remove_each(|_, p| p.row.ask == self.ask);
    }
}
impl Handle<Plugins> for PluginPromptReply {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let p = cx.model[Plugins].prompt.get(&()).ok_or_else(stale)?;
        if p.row.ask != self.prompt || Some(p.window) != cx.link() || cx.now().mono >= p.until || current(cx.model, &p.run.plugin).as_ref() != Some(&p.run) {
            return Err(stale());
        }
        if self.accepted
            && let Asked::Plugin(q) = &p.row.asked
            && q.wants == PromptKind::Choice
            && !q.items.iter().flatten().any(|i| Some(i.as_str()) == self.value.as_ref().map(|v| v.as_str()))
        {
            return Err(bad("Choose one of the offered items."));
        }
        cx.model[Plugins].prompt.remove(&());
        let answer = PluginPromptAnswer { accepted: self.accepted, value: if self.accepted { self.value } else { None } };
        cx.end::<Answer>(&answer, |a| a.ask == self.prompt);
        Ok(Done {}.into())
    }
}
