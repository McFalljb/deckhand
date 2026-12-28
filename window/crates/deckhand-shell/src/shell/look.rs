//! Only the host chooses where to show a pane. Approval, delivery, selection and
//! a successful first render are separate requirements, in that order.
use super::*;
use deckhand_protocol::{
    command::desk::{LookChange, PanelChoice},
    settings::{AutoLayout, PluginLook, PluginPanel, ShippedLook, UiLook, UserLook, UserPanel},
};

#[derive(Clone, Debug, PartialEq)]
pub struct LookOption {
    pub label: String,
    pub change: LookChange,
    pub generation: Option<Count>,
}

impl Shell {
    pub(super) fn current_look(&self) -> Option<&UiLook> {
        if self.recovering {
            return None;
        }
        Some(self.views().settings.as_ref()?.ui_look.as_ref()?.get())
    }

    pub fn recovering(&self) -> bool {
        self.recovering
    }

    /// Only after the trusted picker has observed both the reply and the exact requested look.
    pub fn leave_recovery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.recovering = false;
        self.follow_look(window, cx);
    }

    /// The core advertises the override but withholds its pane entry until selected.
    pub fn look_options(&self) -> Vec<LookOption> {
        let panel = |source| LookChange::Panel(PanelChoice { panel: Line::cleaned("status_bar"), source });
        let mut options = Vec::new();
        let mut own = |label: &str, change| options.push(LookOption { label: label.into(), change, generation: None });
        own("Theme · Shipped palette", LookChange::Theme(ThemeSource::Shipped(ShippedLook {})));
        for key in self.themes.keys() {
            if let Some(name) = key.strip_prefix("themes/") {
                own(&format!("Theme · Personal · {name}"), LookChange::Theme(ThemeSource::User(UserLook { name: Line::cleaned(name) })));
            }
        }
        own("Layout · Shipped", LookChange::Layout(LayoutSource::Shipped(ShippedLook {})));
        own("Layout · Personal if available", LookChange::Layout(LayoutSource::Auto(AutoLayout {})));
        own("Status bar · Shipped", panel(PanelSource::Shipped(ShippedLook {})));
        own("Status bar · Personal if available", panel(PanelSource::User(UserPanel {})));
        for one in self.mods.values().filter(|one| one.verified && approved(&one.bundle, self.views())) {
            let bundle = &one.bundle;
            let (plugin, package) = (&bundle.plugin, bundle.package);
            let pin = |id: &Line| PluginLook { plugin: plugin.clone(), package, id: id.clone() };
            let mut add = |kind: &str, id: &Line, title: &Line, change| {
                options.push(LookOption { label: format!("{kind} · {plugin} @ {:.12} · {id} · {title}", package.to_string()), change, generation: Some(bundle.generation) })
            };
            for t in bundle.manifest.themes.iter().flatten().filter(|t| one.themes.contains_key(&format!("plugin:{plugin}/{}", t.id))) {
                add("Theme", &t.id, &t.title, LookChange::Theme(ThemeSource::Plugin(pin(&t.id))));
            }
            for l in bundle.manifest.layouts.iter().flatten().filter(|l| one.layouts.contains_key(l.id.as_str())) {
                add("Layout", &l.id, &l.title, LookChange::Layout(LayoutSource::Plugin(pin(&l.id))));
            }
            for s in bundle.manifest.panel_overrides.iter().flatten() {
                add("Override status_bar", &s.pane, &s.title, panel(PanelSource::Plugin(PluginPanel { plugin: plugin.clone(), package, pane: s.pane.clone() })));
            }
        }
        options
    }

    /// A recovered answer may precede the new link's files. None means wait for
    /// them, but only while the exact grant remains live. A status choice itself
    /// requests a new descriptor: only its placement needs the completed stream.
    pub fn acknowledges(&self, option: &LookOption) -> Option<bool> {
        use deckhand_protocol::command::automation::PluginState;
        let (plugin, package) = match &option.change {
            LookChange::Theme(ThemeSource::Plugin(pin)) | LookChange::Layout(LayoutSource::Plugin(pin)) => (&pin.plugin, pin.package),
            LookChange::Panel(PanelChoice { source: PanelSource::Plugin(pin), .. }) => (&pin.plugin, pin.package),
            _ => return Some(self.look_options().contains(option)),
        };
        if self.mods.contains_key(&plugin.to_string()) {
            return Some(self.look_options().contains(option));
        }
        let Some(row) = self.views().plugins.as_ref().and_then(|all| all.0.get(plugin)).map(|v| &v.about) else { return Some(false) };
        let live = plugin.machine.is_none()
            && row.plugin == *plugin
            && row.approved == Some(package)
            && option.generation.is_some()
            && row.generation == option.generation
            && row.archived != Some(true)
            && (row.state == PluginState::WaitingForReview || row.state == PluginState::Running && row.package == package)
            && row.capabilities.contains(&PluginCapability::Display)
            && self.views().settings.as_ref().is_some_and(|s| s.plugins_on && !s.plugins_paused);
        if !live {
            return Some(false);
        }
        if let LookChange::Panel(PanelChoice { panel, source: PanelSource::Plugin(pin) }) = &option.change {
            return Some(row.capabilities.contains(&PluginCapability::UiOverride) && row.adds.iter().flat_map(|a| a.panel_overrides.iter().flatten()).any(|s| s.panel == *panel && s.pane == pin.pane));
        }
        None
    }

    pub(super) fn choose_layout(&mut self) {
        let personal = self.personal_layout.as_ref().unwrap_or(&self.shipped.0);
        let selected = match self.current_look().map(|l| &l.layout) {
            Some(LayoutSource::Plugin(pin)) => self.plugin_layout(pin).unwrap_or(personal),
            Some(LayoutSource::Shipped(_)) => &self.shipped.0,
            _ => personal,
        };
        if &self.layout != selected {
            self.layout = selected.clone();
            self.dragged = None;
            self.replaced = true;
        }
    }

    fn status_root(&self) -> Option<(String, String)> {
        let PanelSource::Plugin(pin) = self.current_look()?.panels.get(&Line::cleaned("status_bar"))? else { return None };
        let id = pin.plugin.to_string();
        let one = self.mods.get(&id)?;
        let spec = &one.bundle.manifest;
        (one.verified
            && one.bundle.package == pin.package
            && approved(&one.bundle, self.views())
            && spec.panel_overrides.iter().flatten().any(|s| s.panel.as_str() == "status_bar" && s.pane == pin.pane)
            && script_panes(&one.bundle).any(|(pane, _)| pane == pin.pane.as_str()))
        .then(|| (id, pin.pane.to_string()))
    }

    pub(super) fn unplace(&mut self, window: &mut Window, cx: &mut App) {
        let Some(key) = self.link.placed.take() else { return };
        let pane = self.link.panes.borrow_mut().remove(&key);
        if let Some(one) = self.mods.get_mut(&key.0) {
            if let Some(panes) = &mut one.bundle.manifest.panes {
                panes.retain(|p| p.id.as_str() != key.1);
            }
            if let (Some(Pane::View(view)), Some(provider)) = (pane, &one.provider) {
                provider.retire(&view, window, cx);
            }
        }
    }

    pub(super) fn follow_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_theme(window, cx);
        self.choose_layout();
        // A plugin can change the layout without a file-watcher event.
        self.set_traffic_lights(self.titlebar != Titlebar::System, cx);
        let next = self.status_root();
        if next != *self.link.placed.borrow() {
            self.unplace(window, cx);
            if let Some(key) = next {
                let one = self.mods.remove(&key.0).expect("the verified package");
                let (pane, entry) = script_panes(&one.bundle).find(|(p, _)| *p == key.1).expect("the selected descriptor");
                self.link.placed.replace(Some(key.clone()));
                if self.failures.get(&key).is_some_and(|(hash, generation, n)| (*hash, *generation) == (one.bundle.package, one.bundle.generation) && *n >= 3) {
                    self.link.panes.borrow_mut().insert(key.clone(), Pane::Failed("The pane stopped after three failures.".into()));
                } else if let Some(provider) = &one.provider {
                    self.mount_pane(&one.bundle, provider, &one.scripts, (pane, entry), window, cx);
                }
                self.mods.insert(key.0, one);
            }
            self.replaced = true;
            self.show_problems(cx);
        }
        self.count_generation();
        cx.notify();
    }

    /// Suppress the entire slot, not the built-in controller. The host owns its height.
    pub(super) fn status(&self, fixed: bool, cx: &App) -> Option<AnyElement> {
        if let Some(key) = self.link.placed.borrow().as_ref() {
            if let Some(Pane::View(view)) = self.link.panes.borrow().get(key) {
                let pane = crate::provider::marked_pane(&self.link, key, view.clone().into_any_element());
                return Some(div().w_full().h(px(cx.kit().spacing().xxl)).overflow_hidden().child(pane).into_any_element());
            }
        } else if !matches!(self.current_look()?.panels.get(&Line::cleaned("status_bar")), Some(PanelSource::Shipped(_) | PanelSource::Plugin(_))) {
            return None;
        }
        let built_in = self.shipped_status.as_ref().or_else(|| self.panels.get("status_bar").filter(|p| p.origin == Origin::Bundled))?;
        Some(self.panel("status_bar", built_in, fixed, cx))
    }

    pub(super) fn failed_root(&mut self, id: &str, pane: &str, message: &str, cx: &mut Context<Self>) {
        let Some(one) = self.mods.get(id).filter(|m| approved(&m.bundle, self.views())) else { return };
        let key = (id.to_string(), pane.to_string());
        let (hash, generation, n) = self.failures.entry(key.clone()).or_insert((one.bundle.package, one.bundle.generation, 0));
        debug_assert_eq!((*hash, *generation), (one.bundle.package, one.bundle.generation));
        *n = n.saturating_add(1);
        report_panel(&one.bundle, pane, Some(message), cx);
        if *n >= 3 && self.link.placed.borrow().as_ref() == Some(&key) {
            self.link.panes.borrow_mut().insert(key, Pane::Failed("The pane stopped after three failures.".into()));
            cx.notify();
        }
    }

    pub(super) fn rebuilt(&mut self, key: &(String, String), cx: &mut Context<Self>) {
        if let Some((hash, generation, _)) = self.failures.remove(key)
            && let Some(one) = self.mods.get(&key.0)
            && (hash, generation) == (one.bundle.package, one.bundle.generation)
            && approved(&one.bundle, self.views())
        {
            report_panel(&one.bundle, &key.1, None, cx);
        }
    }
}

pub(super) fn report_panel(bundle: &PluginBundle, pane: &str, why: Option<&str>, cx: &mut Context<Shell>) {
    let panel = PanelRun { plugin: bundle.plugin.clone(), package: bundle.package, generation: bundle.generation, pane: Line::cleaned(pane) };
    let ended = match why {
        Some(message) => PluginRunEnd::Failed(RunFailed { during: PluginRun::Panel, error: Text::new(Line::cleaned(message).as_str()).expect("a cleaned line is text") }),
        None => PluginRunEnd::Well(WentWell {}),
    };
    cx.emit(ShellEvent::PanelReport(Box::new(PluginReport { panel: Some(panel), ended })));
}
