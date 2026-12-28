//! Only a gesture in this machine's own window selects a look. Approval alone never does.
use super::{Plugins, bad, current, stale};
use crate::{
    engine::{Cx, Handle, Outcome},
    model::Model,
    settings::Settings,
};
use deckhand_protocol::{
    caller::Caller,
    command::desk::{Done, LookChange, UiLookSet},
    error::{ErrorCode, Refusal},
    id::PluginId,
    number::Count,
    plugin::{ELIGIBLE_REPLACEMENT_SLOTS, PluginCapability as Cap, PluginManifest},
    settings::{AutoLayout, LayoutSource, PanelSource, ShippedLook, ThemeSource, UiLook},
    text::{Line, Sha256},
};

pub(super) fn window(cx: &Cx<'_>) -> Result<(), Refusal> {
    if !matches!(cx.caller, Caller::UserHere {}) || cx.link().is_none() || cx.link() != cx.model.engine.window() {
        return Err(Refusal::new(ErrorCode::UserOnly, "Only the local window can do this."));
    }
    Ok(())
}

fn approved<'a>(model: &'a Model, id: &PluginId, hash: Sha256, cap: Cap) -> Result<&'a PluginManifest, Refusal> {
    if id.machine.is_some() || current(model, id).is_none_or(|run| run.package != hash) {
        return Err(stale());
    }
    let spec = &model[Plugins].records.get(id).unwrap().approved.as_ref().unwrap().version.manifest.spec;
    spec.capabilities.contains(&cap).then_some(spec).ok_or_else(stale)
}

impl Handle<Plugins> for UiLookSet {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        window(cx)?;
        let mut look = cx.model[Settings].ui_look();
        if self.reset_epoch != look.reset_epoch || look.reset_epoch == Count::MAX {
            return Err(stale());
        }
        match &self.change {
            LookChange::Theme(ThemeSource::Plugin(p)) => {
                let spec = approved(cx.model, &p.plugin, p.package, Cap::Display)?;
                if !spec.themes.iter().flatten().any(|t| t.id == p.id) {
                    return Err(stale());
                }
            }
            LookChange::Layout(LayoutSource::Plugin(p)) => {
                let spec = approved(cx.model, &p.plugin, p.package, Cap::Display)?;
                if !spec.layouts.iter().flatten().any(|l| l.id == p.id) {
                    return Err(stale());
                }
            }
            LookChange::Theme(ThemeSource::User(p)) | LookChange::Layout(LayoutSource::User(p)) => {
                let name = p.name.as_str();
                if !(1..=128).contains(&name.len()) || matches!(name, "." | "..") || name.contains(['/', '\\', ':']) {
                    return Err(bad("Choose a personal look by its name, not a path."));
                }
            }
            LookChange::Panel(choice) => {
                if !ELIGIBLE_REPLACEMENT_SLOTS.contains(&choice.panel.as_str()) {
                    return Err(bad("This slot belongs to Deckhand."));
                }
                if let PanelSource::Plugin(p) = &choice.source {
                    let spec = approved(cx.model, &p.plugin, p.package, Cap::UiOverride)?;
                    if !spec.panel_overrides.iter().flatten().any(|s| s.panel == choice.panel && s.pane == p.pane) {
                        return Err(stale());
                    }
                }
            }
            _ => {}
        }
        let before = look.panels.clone();
        match self.change {
            LookChange::Theme(source) => look.theme = source,
            LookChange::Layout(source) => look.layout = source,
            LookChange::Panel(choice) => {
                look.panels.insert(choice.panel, choice.source);
            }
            LookChange::EmergencyReset(_) => {
                look.theme = ThemeSource::Shipped(ShippedLook {});
                look.layout = LayoutSource::Shipped(ShippedLook {});
                look.panels = ELIGIBLE_REPLACEMENT_SLOTS.iter().map(|slot| (Line::cleaned(slot), PanelSource::Shipped(ShippedLook {}))).collect();
                look.reset_epoch = look.reset_epoch.plus(1);
            }
        }
        for (slot, source) in &before {
            if let PanelSource::Plugin(pin) = source
                && look.panels.get(slot) != Some(source)
            {
                super::bundles::deselected(cx, pin);
            }
        }
        cx.model[Settings].set_ui_look(look);
        cx.lasts();
        Ok(Done {}.into())
    }
}

/// A hold temporarily hides pins. Removal also forgets them, even if identical bytes come back.
fn without(look: &mut UiLook, missing: impl Fn(&PluginId, Sha256) -> bool) {
    if matches!(&look.theme, ThemeSource::Plugin(p) if missing(&p.plugin, p.package)) {
        look.theme = ThemeSource::Shipped(ShippedLook {});
    }
    if matches!(&look.layout, LayoutSource::Plugin(p) if missing(&p.plugin, p.package)) {
        look.layout = LayoutSource::Auto(AutoLayout {});
    }
    look.panels.retain(|_, source| !matches!(source, PanelSource::Plugin(p) if missing(&p.plugin, p.package)));
}

pub(super) fn effective(model: &Model) -> UiLook {
    let mut look = model[Settings].ui_look();
    without(&mut look, |id, hash| current(model, id).is_none_or(|run| run.package != hash));
    look
}

pub(super) fn uninstalled(cx: &mut Cx<'_>, id: &PluginId) {
    let mut look = cx.model[Settings].ui_look();
    without(&mut look, |plugin, _| plugin == id);
    if look != cx.model[Settings].ui_look() {
        look.reset_epoch = look.reset_epoch.plus(1);
        cx.model[Settings].set_ui_look(look);
    }
}
