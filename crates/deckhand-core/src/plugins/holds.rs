//! Stops belong to an id or to the desk; a new version cannot clear either.
use super::{Hold, News, Plugins, brakes, current};
use crate::{
    engine::{Cx, Handle, Outcome, tokens},
    ledger,
};
use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        automation::{PluginAllowHideRows, PluginDisable, PluginDisableReply, PluginPauseAll, PluginSetEnabled},
        desk::{Done, NoticeKind},
        library::LedgerKind,
    },
    error::{ErrorCode, Refusal},
    id::{PluginId, StoreEpoch},
    policy::Reach,
    text::{Line, Wall},
    which::OrAll,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Switches {
    pub on: bool,
    pub paused: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undo_brake: bool,
    pub hide: bool,
    pub since: Option<Wall>,
    epoch: Option<StoreEpoch>,
}
impl Plugins {
    pub(super) fn settings(&self) -> Switches {
        let mut settings = self.switches.get(&()).copied().unwrap_or_default();
        if self.switches.has_unread() || self.records.has_unread() {
            settings.paused = true;
        }
        settings
    }
}
pub(super) fn start(cx: &mut Cx<'_>) {
    let epoch = cx.model.engine.epoch();
    let mut settings = cx.model[Plugins].settings();
    if cx.model[Plugins].records.has_unread() || cx.model[Plugins].switches.has_unread() {
        crate::harness::deactivate_all_plugins(cx);
        crate::activity::post(cx, NoticeKind::Plugin, "Plugins paused because approval records cannot be read.", None);
    } else if settings.epoch.is_some_and(|old| old != epoch) {
        settings.paused = true;
        crate::harness::deactivate_all_plugins(cx);
        crate::activity::post(cx, NoticeKind::Plugin, "Plugins paused after recovery. Review them before resuming.", None);
    }
    settings.epoch = Some(epoch);
    if !cx.model[Plugins].switches.has_unread() {
        cx.model[Plugins].switches.insert((), settings);
    }
}

fn stopped(cx: &mut Cx<'_>, id: &PluginId) {
    if let Some(run) = current(cx.model, id) {
        cx.tell(News::Stopped(run));
    }
    if let Some(row) = cx.model[Plugins].records.change(id) {
        row.generation += 1;
    }
}
pub(super) fn retire(cx: &mut Cx<'_>, id: &PluginId) {
    stopped(cx, id);
    crate::harness::deactivate_plugin(cx, id);
    tokens::revoke(cx, |who| matches!(who, Caller::Plugin { plugin } if plugin == id));
}
fn stop_all(cx: &mut Cx<'_>, disable: bool) {
    let ids: Vec<_> = cx.model[Plugins].records.iter().map(|(id, _)| id.clone()).collect();
    for id in ids {
        stopped(cx, &id);
        if disable {
            cx.model[Plugins].records.change(&id).expect("known").hold = Some(Hold::User);
        }
    }
    crate::harness::deactivate_all_plugins(cx);
    tokens::revoke(cx, |who| matches!(who, Caller::Plugin { .. }));
}
pub(super) fn hold(cx: &mut Cx<'_>, id: &PluginId, hold: Hold) {
    retire(cx, id);
    let row = cx.model[Plugins].records.change(id).expect("known plugin");
    row.hold = Some(hold);
}
fn set(cx: &mut Cx<'_>, settings: Switches) {
    if !cx.model[Plugins].switches.has_unread() {
        cx.model[Plugins].switches.insert((), settings);
    }
    cx.lasts();
}
pub(super) fn pause(cx: &mut Cx<'_>, paused: bool) {
    let mut switches = cx.model[Plugins].settings();
    if paused {
        stop_all(cx, false);
    } else {
        switches.since = Some(brakes::resume(cx));
        switches.undo_brake = false;
    }
    switches.paused = paused;
    set(cx, switches);
}
pub(super) fn trip(cx: &mut Cx<'_>) {
    stop_all(cx, false);
    set(cx, Switches { paused: true, undo_brake: true, ..cx.model[Plugins].settings() });
}
fn audit(cx: &mut Cx<'_>, action: &str, what: &str) {
    ledger::chosen_for_good(cx, LedgerKind::Plugin, Line::cleaned(action), Line::cleaned(what));
}
impl Handle<Plugins> for PluginDisable {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PluginDisableReply> {
        match self.which {
            OrAll::This(one) => {
                if cx.model[Plugins].records.get(&one.plugin).is_none() {
                    return Err(Refusal::new(ErrorCode::NotFound, "Unknown plugin."));
                }
                hold(cx, &one.plugin, Hold::User);
                audit(cx, "disabled", one.plugin.local.as_str());
            }
            OrAll::All(_) => {
                stop_all(cx, true);
                audit(cx, "disabled", "all plugins");
            }
        }
        cx.lasts();
        Ok(PluginDisableReply { warnings: vec![] }.into())
    }
}
impl Handle<Plugins> for PluginPauseAll {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::OwnSession, Is::all_plugins(self.paused)))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if !self.paused && (cx.model[Plugins].switches.has_unread() || cx.model[Plugins].records.has_unread()) {
            return Err(super::bad("Plugin approvals cannot be read."));
        }
        pause(cx, self.paused);
        audit(cx, if self.paused { "paused" } else { "resumed" }, "all plugins");
        Ok(Done {}.into())
    }
}
impl Handle<Plugins> for PluginSetEnabled {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let switches = cx.model[Plugins].settings();
        if switches.on != self.on {
            if !self.on {
                stop_all(cx, false);
            }
            set(cx, Switches { on: self.on, ..switches });
            audit(cx, if self.on { "enabled" } else { "disabled" }, "plugin support");
        }
        Ok(Done {}.into())
    }
}
impl Handle<Plugins> for PluginAllowHideRows {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        set(cx, Switches { hide: self.on, ..cx.model[Plugins].settings() });
        audit(cx, if self.on { "allowed" } else { "disallowed" }, "hiding rows");
        Ok(Done {}.into())
    }
}
