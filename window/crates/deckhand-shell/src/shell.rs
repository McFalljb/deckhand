//! The window's programmable part: its layout, and the panels and mods' panes in it.

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use deckhand_kit::{DeckhandTheme, KitThemeExt as _, Overlays, TRAFFIC_LIGHTS_WIDTH as LIGHTS_WIDTH, TextSize, ThemeAppearance, ThemeRegistry, apply_theme};
use deckhand_protocol::{
    command::{
        Command,
        automation::{PanelRun, PluginReport, PluginRun, PluginRunEnd, RunFailed, WentWell},
        desk::{LeftTab, ViewLayout},
    },
    id::PluginId,
    number::Count,
    plugin::{PaneKind, PluginBundle, PluginCapability},
    settings::{self, Appearance, LayoutSource, PanelSource, Setting, ThemeSource},
    text::{Line, Sha256, Text},
    view::{NavigationView, Views, ViewsDelta},
};
pub use deckhand_session::ModCode;
use deckhand_shown::{CoreIs, Moved, Shown, Step};
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Bounds, Context, Div, DragMoveEvent, Empty, Entity, EntityId, EventEmitter, ExternalPaths, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Render, SharedString, Size, StatefulInteractiveElement as _, StyleRefinement, Styled, Subscription, Window, canvas, div, prelude::FluentBuilder as _, px,
};
use gpui_shell::{ScriptView, anyhow};
use serde_json::{Map, Value, json};
use sha2::Digest as _;

use crate::{
    components::{self, OpenSelects, WindowOverlays},
    files,
    inspect::{Fresh, InspectFrameReset, InspectRecorder, PanelMeta, TabNames},
    keys::{self, Keys},
    layout::{self, Kind, Layout, Manifest, Node},
    provider::{Failure, Link, Pane, Provider, Sources, own_sources},
    surface::{HostApi, Marked},
    telemetry::{TimedPanel, Timing},
    trust::{End, Origin, Request, Trust},
    views,
};

mod look;
pub use look::LookOption;
use look::report_panel;

/// The least the column that grows is drawn at: the others get narrower first.
const GROW_MIN: f32 = 360.;
/// How wide the place is that takes hold of a column's edge. The line between two columns is in it.
const GRIP: f32 = 5.;

const LIGHTS_HEIGHT: Pixels = px(44.); // kit-lint-allow: no-raw-size (AppKit titlebar height including vertical margins)
const TITLE_WIDTH: Pixels = px(260.); // kit-lint-allow: no-raw-size (macOS controls, wordmark, Search, bell and Bridge toggle)

#[derive(Clone, Copy, PartialEq, Eq)]
enum Titlebar {
    System,
    Bridge,
    Inset,
}

/// The field the shipped layout shows the inspector by. No script sets it: [`Shell::inspector_shown`].
const INSPECTOR_SHOWN: &str = "ui.inspector_shown";

/// Longer than an editor takes to replace a file, shorter than anyone waits.
const SETTLE: Duration = Duration::from_millis(60);

#[derive(Clone, Debug)]
pub struct ShellOptions {
    /// `window/defaults`, or its copy in the app.
    pub defaults_dir: PathBuf,
    /// The user's own files, which need not exist.
    pub user_dir: Option<PathBuf>,
    /// Watch the user's files, and with `Watch::Everything` the window's own too (development).
    pub watch: Watch,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Watch {
    Nothing,
    UserFiles,
    Everything,
}

/// What the window has to act on.
#[derive(Clone, PartialEq, Debug)]
pub enum ShellEvent {
    /// Bind [`Shell::keys`] again.
    KeysChanged,
    /// [`Shell::origin_labels`] are others now.
    OriginsChanged,
    /// Files of another program, dropped where nothing takes them.
    Dropped(Vec<PathBuf>),
    /// [`Shell::work_size`] is another now.
    WorkResized,
    /// Something in the window's own state is another ([`Shell::ui`]).
    UiChanged,
    /// A script failed. It is contained: this is for the log.
    ScriptFailed(Failure),
    PanelReport(Box<PluginReport>),
}

/// One panel in its slot.
struct Panel {
    manifest: Manifest,
    origin: Origin,
    /// Match the mounted entry and slot, not the files on disk after a rejected edit.
    shipped_entry: bool,
    /// Or why there is nothing to draw.
    view: Result<Entity<ScriptView>, String>,
    /// `view`, as it is drawn.
    timed: Option<Entity<TimedPanel>>,
}

struct Mod {
    bundle: PluginBundle,
    // A failed integrity check leaves a diagnostic in the slot, never an advertised destination.
    verified: bool,
    themes: BTreeMap<String, Arc<DeckhandTheme>>,
    layouts: BTreeMap<String, Layout>,
    scripts: Rc<Sources>,
    /// `None`: no script panes, it failed, or was stopped too often.
    provider: Option<Provider>,
}

/// What the scripts have not been told of yet.
#[derive(Default)]
struct Pending {
    steps: Vec<Rc<Step>>,
    mods: Option<BTreeMap<String, Option<ModCode>>>,
    reset_mods: bool,
    /// They speak of what the steps show.
    ended: Vec<(u64, End)>,
    /// What working the steps out took.
    took: Duration,
}

/// What a panel shows that isn't on the core's views yet (`not_yet` in its `panel.json`).
const NOT_YET: &str = "This part of Deckhand can't talk to the new background core yet.";

/// The field of the column whose edge the pointer drags.
struct ColumnDrag(String);

/// A column's width that the user set by its edge, until the field it is from says one.
struct Dragged {
    from: String,
    width: f32,
    /// What the field said meanwhile.
    was: Option<Value>,
    held: bool,
}

/// See the module's documentation. One per window.
pub struct Shell {
    options: ShellOptions,
    api: Rc<dyn HostApi>,
    dragged: Option<Dragged>,
    titlebar: Titlebar,
    link: Rc<Link>,
    overlays: Entity<Overlays>,
    shown: Shown,
    /// The store's `mods` slice.
    mods_slice: Value,
    pending: Option<Pending>,

    defaults: Sources,
    user: Sources,
    layout: Layout,
    personal_layout: Option<Layout>,
    keys: Keys,
    /// The window's own, as they were valid last: what [`Self::reset_to_shipped`] goes back to while
    /// `defaults` is being edited.
    shipped: (Layout, Keys),
    /// The fields `layout` follows, as they were drawn or told last.
    followed: Vec<Option<Value>>,
    /// [`Self::page_open`] as it was told last.
    page: bool,
    /// The user's themes that are valid, by their file's name.
    themes: BTreeMap<String, String>,
    bundled: Provider,
    /// Made with the user's first panel.
    local: Option<Provider>,
    panels: BTreeMap<String, Panel>,
    /// During recovery personal views keep their drafts, but no longer draw or receive updates.
    parked: Option<BTreeMap<String, Panel>>,
    recovering: bool,
    shipped_status: Option<Panel>,
    failures: BTreeMap<(String, String), (Sha256, Count, u8)>,
    mods: BTreeMap<String, Mod>,
    /// What is wrong now, by file or script.
    problems: BTreeMap<String, String>,
    /// How often what the files say took the place of what was drawn: [`Self::ui_generation`].
    generation: u64,
    /// Some of it did since `generation` was counted.
    replaced: bool,
    _watcher: Option<notify::RecommendedWatcher>,
    _appearance: Subscription,
}

impl EventEmitter<ShellEvent> for Shell {}

impl Shell {
    /// Starts the shell of `window`. Call `gpui_kit::init`, `deckhand_kit::init` and
    /// [`crate::init`] first. An error is one of the window's own files; the user's never are.
    pub fn open(options: ShellOptions, host: Rc<dyn HostApi>, window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let defaults = files::read(&options.defaults_dir)?;
        let shipped = |name: &str| defaults.get(name).map(String::as_str).ok_or_else(|| anyhow::anyhow!("{} has no {name}", options.defaults_dir.display()));
        let layout = Layout::parse(shipped("layouts/main.json")?).map_err(|why| anyhow::anyhow!("layouts/main.json: {why}"))?;
        shipped("keys.json")?;
        let keys = Keys::parse(key_sources(&defaults)).map_err(|why| anyhow::anyhow!("keys.json: {why}"))?;

        let link = Link::new(host.clone());
        link.window.set(Some(window.window_handle()));
        let bundled = Provider::new(Trust::Bundled, &defaults, &link)?;
        let overlays = cx.new(Overlays::new);
        let id = window.window_handle().window_id();
        cx.default_global::<WindowOverlays>().set(id, &overlays);
        Ok(cx.new(|cx| {
            *link.shell.borrow_mut() = cx.weak_entity();
            cx.on_release(move |this: &mut Self, cx| cx.default_global::<WindowOverlays>().remove(id, &this.overlays)).detach();
            let appearance = cx.observe_window_appearance(window, Self::follow_theme);
            cx.observe_global::<OpenSelects>(|_, cx| cx.notify()).detach();
            let mut this = Self {
                options,
                api: host,
                dragged: None,
                titlebar: Titlebar::System,
                link,
                overlays,
                shown: Shown::default(),
                mods_slice: json!({ "items": [] }),
                pending: None,
                defaults,
                user: Sources::new(),
                shipped: (layout.clone(), keys.clone()),
                followed: Vec::new(),
                page: false,
                layout,
                personal_layout: None,
                keys,
                themes: BTreeMap::new(),
                bundled,
                local: None,
                panels: BTreeMap::new(),
                parked: None,
                recovering: false,
                shipped_status: None,
                failures: BTreeMap::new(),
                mods: BTreeMap::new(),
                problems: BTreeMap::new(),
                generation: 0,
                replaced: false,
                _watcher: None,
                _appearance: appearance,
            };
            let shipped: BTreeSet<String> = layout::panels(&this.defaults).into_keys().map(String::from).collect();
            this.load_panels(&shipped, window, cx);
            this.reload(window, cx);
            this
        }))
    }

    // ---- what the core says ----

    /// The views of `core` moved: by this, or `None`, they came whole. Nothing is done for it before the next [`Self::step`].
    pub fn came(&mut self, core: CoreIs, moved: Option<Box<ViewsDelta>>) {
        self.shown.came(core, moved);
    }

    /// The window shows what `core` shows `now`, whatever came since the last time. The scripts are told once for all steps of
    /// one turn. What is different, for the window's own part of it; `None`: nothing.
    pub fn step(&mut self, core: CoreIs, now: &Views, cx: &mut Context<Self>) -> Option<Rc<Step>> {
        let started = Instant::now();
        let step = Rc::new(self.shown.step(core, now)?);
        if step.anew {
            self.failures.clear();
            self.forget_mods(None, cx);
        }
        self.pend(cx, |pending| {
            pending.steps.push(step.clone());
            pending.took += started.elapsed();
        });
        Some(step)
    }

    /// What the window shows of the core.
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    pub fn shown_mut(&mut self) -> &mut Shown {
        &mut self.shown
    }

    /// Everything the core shows this window, as of the last step.
    pub fn views(&self) -> &Views {
        self.shown.views()
    }

    /// Complete deliveries are changes, not a snapshot of every package.
    pub fn run_mods(&mut self, mods: Vec<ModCode>, cx: &mut Context<Self>) {
        self.pend(cx, |pending| {
            pending.mods.get_or_insert_default().extend(mods.into_iter().map(|one| (one.bundle.plugin.to_string(), Some(one))));
        });
    }

    /// The core streams the same files again to add or remove a replacement entry.
    /// Keep the ordinary views only for the identical, still-authorized package.
    /// Nothing in the header is mounted before the completed delivery.
    pub fn refreshing(&mut self, header: PluginBundle, cx: &mut Context<Self>) {
        let keep =
            self.mods.get(&header.plugin.to_string()).is_some_and(|old| old.verified && same_files(&old.bundle, &header) && approved(&old.bundle, self.views()) && approved(&header, self.views()));
        if !keep {
            self.forget_mods(Some(header.plugin), cx);
        }
    }

    /// A removal, a refresh that may never finish, or (with `None`) the end of this link.
    pub fn forget_mods(&mut self, plugin: Option<PluginId>, cx: &mut Context<Self>) {
        self.pend(cx, |pending| {
            if let Some(id) = plugin {
                pending.mods.get_or_insert_default().insert(id.to_string(), None);
            } else {
                pending.mods = None;
                pending.reset_mods = true;
            }
        });
    }

    /// Verified resources are not in the registry addressable by a setting or personal file.
    fn resources(&self, look: &settings::PluginLook) -> Option<&Mod> {
        let one = self.mods.get(&look.plugin.to_string())?;
        (!self.recovering && one.verified && one.bundle.package == look.package && approved(&one.bundle, self.views())).then_some(one)
    }

    pub fn plugin_theme(&self, look: &settings::PluginLook) -> Option<&Arc<DeckhandTheme>> {
        self.resources(look)?.themes.get(&format!("plugin:{}/{}", look.plugin, look.id))
    }

    pub fn plugin_layout(&self, look: &settings::PluginLook) -> Option<&Layout> {
        self.resources(look)?.layouts.get(look.id.as_str())
    }

    /// The one end of what [`HostApi::send`] had as `id`. The script hears of it once it has been told of every step before.
    pub fn ended(&mut self, id: u64, end: impl Into<End>) {
        let end = end.into();
        match &mut self.pending {
            Some(pending) => pending.ended.push((id, end)),
            None => self.link.ended(id, &end),
        }
    }

    /// The core answered the command that [`HostApi::send`] had as `id`, though its end may come later: the user is asked first.
    pub fn answered(&self, id: u64) {
        self.link.answered(id);
    }

    /// How long the core took to answer a command that is no script's.
    pub fn command_took(&self, kind: &str, took: Duration) {
        self.link.took(Timing::Command, kind, took);
    }

    /// How long the window took lately: `PerfSnapshot` in `deckhand.d.ts`.
    pub fn perf_snapshot(&self) -> Value {
        self.link.telemetry.borrow().snapshot()
    }

    fn pend(&mut self, cx: &mut Context<Self>, note: impl FnOnce(&mut Pending)) {
        let first = self.pending.is_none();
        note(self.pending.get_or_insert_default());
        if first {
            let flush = Self::in_window(cx, Self::flush);
            cx.defer(flush);
        }
    }

    /// `body` of this shell in its window.
    fn in_window(cx: &Context<Self>, body: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> impl FnOnce(&mut App) + 'static {
        let this = cx.weak_entity();
        move |cx| {
            let Some(window) = this.read_with(cx, |this, _| this.link.window.get()).ok().flatten() else { return };
            window.update(cx, |_, window, cx| this.update(cx, |this, cx| body(this, window, cx))).ok();
        }
    }

    /// Tells every context what changed, and none of them what is not for it.
    pub(crate) fn flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.pending.take() else { return };
        // Retire obsolete providers before any of them hears a new store or command reply.
        let mut changes = pending.mods;
        for (id, one) in &self.mods {
            if pending.reset_mods || !approved(&one.bundle, self.views()) {
                changes.get_or_insert_default().entry(id.clone()).or_default();
            }
        }
        let rows = self.shown.views().plugins.as_ref();
        self.failures.retain(|(id, _), (hash, generation, _)| {
            rows.and_then(|all| all.0.get(&id.parse().ok()?)).is_some_and(|row| row.about.approved == Some(*hash) && row.about.generation == Some(*generation))
        });
        let look_changed = changes.is_some() || pending.steps.iter().any(|step| if let Moved::Part(moved) = &step.moved { moved.settings.is_some() } else { true });
        if let Some(changes) = changes {
            self.runs(changes, pending.reset_mods, window, cx);
        }
        if look_changed {
            self.follow_look(window, cx);
        }
        if !pending.steps.is_empty() {
            let started = Instant::now();
            // (all there is says everything that the steps beside it do)
            let whole = pending.steps.iter().find(|step| step.moved == Moved::Whole);
            for step in whole.map_or(&pending.steps[..], std::slice::from_ref) {
                self.tell(&step.moved, window, cx);
            }
            self.follow_layout(cx);
            self.link.took(Timing::Frame, "views", pending.took + started.elapsed());
        }
        pending.ended.iter().for_each(|(id, end)| self.link.ended(*id, end));
    }

    fn tell(&self, moved: &Moved, window: &mut Window, cx: &mut Context<Self>) {
        let function = if *moved == Moved::Whole { "whole" } else { "moved" };
        if let Some(text) = views::message(self.views(), moved, &Trust::Bundled) {
            for provider in std::iter::once(&self.bundled).chain(&self.local) {
                provider.call(function, &text, window, cx);
            }
        }
        for provider in self.mods.values().filter_map(|one| one.provider.as_ref()) {
            if let Some(text) = views::message(self.views(), moved, &provider.trust) {
                provider.call(function, &text, window, cx);
            }
        }
    }

    /// Draws the layout again when a field it names is another one, and tells who observes this of a page
    /// that came or went. The panels draw themselves.
    fn follow_layout(&mut self, cx: &mut Context<Self>) {
        if self.dragged.as_ref().is_some_and(|d| !d.held && d.was != self.look(&d.from)) {
            self.dragged = None;
        }
        let (fields, page) = (self.fields(), self.page_open());
        if std::mem::replace(&mut self.page, page) != page {
            cx.notify();
        }
        if fields != self.followed {
            self.followed = fields; // (back to what is drawn is a change too: who observes this heard of the other)
            cx.notify();
        }
    }

    fn fields(&self) -> Vec<Option<Value>> {
        self.layout.fields().into_iter().chain(self.host_gallery().then_some("ui.kit_gallery")).map(|path| self.look(path)).collect()
    }

    /// Everything a new context has missed.
    fn catch_up(&self, provider: &Provider, window: &mut Window, cx: &mut App) {
        if self.shown.has_views()
            && let Some(text) = views::message(self.views(), &Moved::Whole, &provider.trust)
        {
            provider.call("whole", &text, window, cx);
        }
        if !provider.trust.is_mod() {
            provider.call("mods", &self.mods_slice.to_string(), window, cx);
            let ui = Value::Object(self.link.ui.borrow().clone());
            provider.call("ui", &ui.to_string(), window, cx);
        }
    }

    /// The look the settings name, in the appearance they or the system ask for and the user's sizes.
    fn follow_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &self.views().settings else { return };
        let (mut name, mut wanted, mut sizes, mut still) = (deckhand_kit::DEFAULT_THEME, Appearance::System, (TextSize::default(), 0.), false);
        for setting in &settings.settings.0 {
            match setting {
                Setting::Theme(theme) if !self.recovering => name = theme.as_str(),
                Setting::Appearance(appearance) => wanted = *appearance,
                Setting::TextSize(size) => {
                    sizes.0 = match size {
                        settings::TextSize::Small => TextSize::Small,
                        settings::TextSize::Medium => TextSize::Medium,
                        settings::TextSize::Default => TextSize::Default,
                        settings::TextSize::Large => TextSize::Large,
                    }
                }
                Setting::TerminalTextSize(points) => sizes.1 = f32::from(*points),
                Setting::ReduceMotion(on) => still = *on,
                _ => {}
            }
        }
        let appearance = match wanted {
            Appearance::Light => ThemeAppearance::Light,
            Appearance::Dark => ThemeAppearance::Dark,
            Appearance::System => match window.appearance() {
                gpui_kit::WindowAppearance::Light | gpui_kit::WindowAppearance::VibrantLight => ThemeAppearance::Light,
                _ => ThemeAppearance::Dark,
            },
        };
        deckhand_kit::set_preferences(|p| ((p.text_size, p.code_size), p.reduce_motion) = (sizes, still), cx);
        let registry = cx.global::<ThemeRegistry>();
        let preferred = match self.current_look().map(|look| &look.theme) {
            Some(ThemeSource::Plugin(pin)) => self.plugin_theme(pin),
            Some(ThemeSource::User(user)) => registry.get(user.name.as_str()),
            Some(ThemeSource::Shipped(_)) => ThemeRegistry::shipped(name).or_else(|| ThemeRegistry::shipped(deckhand_kit::DEFAULT_THEME)),
            None => None,
        };
        let wanted = preferred.or_else(|| registry.get(name)).or_else(|| ThemeRegistry::shipped(deckhand_kit::DEFAULT_THEME)).expect("the default ships");
        let now = cx.kit();
        if !Arc::ptr_eq(wanted, &now.theme) || now.appearance != appearance {
            deckhand_kit::theme::apply_resolved(wanted.clone(), appearance, cx);
        }
    }

    // ---- the window's own state ----

    /// Changes the `ui` slice every panel sees; `null` takes a field out.
    pub fn set_ui(&mut self, partial: Map<String, Value>, cx: &mut Context<Self>) {
        self.merge_ui(partial, None, cx);
    }

    /// `from` has it already.
    pub(crate) fn merge_ui(&mut self, partial: Map<String, Value>, from: Option<Trust>, cx: &mut Context<Self>) {
        if from == Some(Trust::User) && self.parked.is_some() {
            return;
        }
        let text = Value::Object(partial.clone()).to_string();
        {
            let mut ui = self.link.ui.borrow_mut();
            for (key, value) in partial {
                if value.is_null() {
                    ui.remove(&key)
                } else {
                    ui.insert(key, value)
                };
            }
        }
        let tell = Self::in_window(cx, move |this, window, cx| {
            for provider in std::iter::once(&this.bundled).chain(&this.local) {
                if Some(&provider.trust) != from.as_ref() {
                    provider.call("ui", &text, window, cx);
                }
            }
        });
        cx.defer(tell);
        cx.emit(ShellEvent::UiChanged);
        self.follow_layout(cx);
    }

    /// A field of the `ui` slice.
    pub fn ui(&self, field: &str) -> Option<Value> {
        self.link.ui.borrow().get(field).cloned()
    }

    /// A field by its path: `ui.…` is the window's own, any other one of [`layout::FIELDS`].
    fn look(&self, path: &str) -> Option<Value> {
        if path == INSPECTOR_SHOWN {
            return Some(self.inspector_shown().into());
        }
        if let Some(field) = path.strip_prefix("ui.") {
            return self.ui(field);
        }
        let views = self.views();
        let navigation = |of: fn(&NavigationView) -> Value| views.navigation.as_ref().map(of);
        match path {
            "navigation.left_open" => navigation(|it| it.left_open.into()),
            "navigation.right_open" => navigation(|it| it.right_open.into()),
            "navigation.left_width" => navigation(|it| it.left_width.into()),
            "navigation.right_width" => navigation(|it| it.right_width.into()),
            "navigation.drawer_width" => navigation(|it| it.drawer_width.into()),
            "desk.atlas_open" => views.desk.as_ref().map(|it| it.atlas_open.into()),
            _ => None,
        }
    }

    // ---- files ----

    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let user = self.options.user_dir.as_ref().filter(|_| self.options.watch != Watch::Nothing);
        let own = (self.options.watch == Watch::Everything).then_some(&self.options.defaults_dir);
        let dirs: Vec<&PathBuf> = user.into_iter().chain(own).collect();
        if dirs.is_empty() {
            return;
        }
        let (sender, receiver) = async_channel::bounded(1);
        let noticed = move |event: notify::Result<notify::Event>| {
            // the shell's own `.error` files are none of these
            let ours = |path: &PathBuf| path.extension().is_none_or(|ext| ext == "js" || ext == "json");
            if event.is_ok_and(|event| !event.kind.is_access() && event.paths.iter().any(ours)) {
                sender.try_send(()).ok();
            }
        };
        let started = notify::recommended_watcher(noticed).and_then(|mut watcher| {
            for dir in dirs {
                std::fs::create_dir_all(dir)?;
                notify::Watcher::watch(&mut watcher, dir, notify::RecursiveMode::Recursive)?;
            }
            Ok(watcher)
        });
        match started {
            Ok(watcher) => {
                self._watcher = Some(watcher);
                self.problems.remove("watch");
            }
            Err(error) => return drop(self.problems.insert("watch".into(), format!("Could not watch UI files. Try Help → Reload UI Files: {error}"))),
        }
        cx.spawn_in(window, async move |this, cx| {
            while receiver.recv().await.is_ok() {
                cx.background_executor().timer(SETTLE).await;
                receiver.try_recv().ok();
                if this.update_in(cx, Self::read_changes).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// At startup and on explicit reload, renew the watch before scanning so the next save is
    /// covered even if the previous watch went silent. Ordinary edits reuse the same watcher.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.watch(window, cx);
        self.read_changes(window, cx);
    }

    /// A file that does not load leaves what it replaces on screen and says why in `<name>.error`.
    fn read_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut touched = BTreeSet::new();
        if self.options.watch == Watch::Everything {
            match files::read(&self.options.defaults_dir) {
                Ok(defaults) => {
                    let changed = files::changed(&self.defaults, &defaults);
                    self.defaults = defaults;
                    touched.extend(self.reload_defaults(&changed, window, cx));
                }
                Err(error) => drop(self.problems.insert("defaults".into(), error.to_string())),
            }
        }
        if let Some(dir) = self.options.user_dir.clone() {
            match files::read(&dir) {
                Ok(user) => {
                    self.problems.remove("files");
                    let changed = files::changed(&self.user, &user);
                    self.user = user;
                    touched.extend(self.reload_user(&changed, window, cx));
                }
                // what could not be read keeps everything as it is
                Err(error) => drop(self.problems.insert("files".into(), error.to_string())),
            }
        }
        self.load_panels(&touched, window, cx);
        self.set_traffic_lights(self.titlebar != Titlebar::System, cx);
        self.count_generation();
        self.show_problems(cx);
        cx.notify();
    }

    fn count_generation(&mut self) {
        self.generation += u64::from(std::mem::take(&mut self.replaced));
    }

    /// Goes up with each hot reload that changed a panel, a mod's pane, the layout or a theme. One that
    /// failed, and left what was there, does not count.
    pub fn ui_generation(&self) -> u64 {
        self.generation
    }

    /// The panels to load again.
    fn reload_defaults(&mut self, changed: &BTreeSet<String>, window: &mut Window, cx: &mut Context<Self>) -> BTreeSet<String> {
        let mut touched = files::panels_of(changed);
        if changed.iter().any(|path| path.starts_with("lib/")) {
            // the store is evaluated once in a context: a new one is a new context
            match Provider::new(Trust::Bundled, &self.defaults, &self.link) {
                Ok(provider) => {
                    self.catch_up(&provider, window, cx);
                    self.bundled = provider;
                    self.local = None;
                    self.problems.remove("lib");
                    touched.extend(self.panel_names());
                }
                Err(error) => drop(self.problems.insert("lib".into(), format!("{error:#}"))),
            }
        }
        if changed.contains("layouts/main.json") {
            if let Some(layout) = self.defaults.get("layouts/main.json").and_then(|source| Layout::parse(source).ok()) {
                self.shipped.0 = layout;
            }
            self.load_layout();
        }
        if changed.iter().any(|path| path.starts_with("keys")) {
            if self.defaults.contains_key("keys.json")
                && let Ok(keys) = Keys::parse(key_sources(&self.defaults))
            {
                self.shipped.1 = keys;
            }
            self.load_keys(cx);
        }
        touched
    }

    /// The panels to load again.
    fn reload_user(&mut self, changed: &BTreeSet<String>, window: &mut Window, cx: &mut Context<Self>) -> BTreeSet<String> {
        if changed.contains("layouts/main.json") {
            self.load_layout();
        }
        if changed.iter().any(|path| path.starts_with("keys")) {
            self.load_keys(cx);
        }
        if changed.iter().any(|path| path.starts_with("themes/")) {
            self.load_themes(window, cx);
        }
        let mut touched = files::panels_of(changed);
        if changed.iter().any(|path| path.starts_with("lib/")) {
            touched.extend(layout::panels(&self.user).into_keys().map(String::from));
        }
        touched
    }

    /// Notes what is wrong with the user's `name`, or that nothing is, here and in `<name>.error`.
    fn report(&mut self, name: &str, result: Result<(), String>) {
        let error = result.err();
        if let Some(dir) = &self.options.user_dir
            && (error.is_some() || self.problems.contains_key(name) || dir.join(format!("{name}.error")).exists())
        {
            files::report(dir, name, error.as_deref());
        }
        match error {
            Some(error) => drop(self.problems.insert(name.into(), error)),
            None => drop(self.problems.remove(name)),
        }
    }

    fn load_layout(&mut self) {
        let source = self.user.get("layouts/main.json").or(self.defaults.get("layouts/main.json")).cloned().unwrap_or_default();
        let result = Layout::parse(&source).map(|layout| {
            self.personal_layout = self.user.contains_key("layouts/main.json").then_some(layout);
            self.choose_layout();
            self.replaced = true;
        });
        self.report("layouts/main", result);
    }

    fn load_keys(&mut self, cx: &mut Context<Self>) {
        let sources = key_sources(&self.defaults).chain(key_sources(&self.user));
        let result = Keys::parse(sources).map(|keys| {
            if self.keys != keys {
                self.keys = keys;
                cx.emit(ShellEvent::KeysChanged);
            }
        });
        self.report("keys", result);
    }

    fn load_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut results = Vec::new();
        let mut good = BTreeMap::new();
        for (name, source) in files::themes(&self.user) {
            let result = check_theme(name, source);
            let source = if result.is_ok() { Some(source.to_string()) } else { self.themes.get(name).cloned() };
            good.extend(source.map(|source| (name.to_string(), source)));
            results.push((name.to_string(), result));
        }
        for gone in self.themes.keys().filter(|name| !good.contains_key(*name)) {
            results.push((gone.clone(), Ok(())));
        }
        let mut registry = ThemeRegistry::builtin();
        for source in good.values() {
            registry.load(source).expect("it was checked");
        }
        self.replaced |= self.themes != good;
        self.themes = good;
        cx.set_global(registry);
        for (name, result) in results {
            self.report(&name, result);
        }
        self.follow_theme(window, cx);
    }

    fn panel_names(&self) -> BTreeSet<String> {
        layout::panels(&self.defaults).into_keys().chain(layout::panels(&self.user).into_keys()).map(String::from).collect()
    }

    /// Loads each of `names` as the files have it now: the user's before the window's own. One that
    /// fails leaves the panel that is there.
    fn load_panels(&mut self, names: &BTreeSet<String>, window: &mut Window, cx: &mut Context<Self>) {
        if names.is_empty() {
            return;
        }
        let shipped = Rc::new(own_sources(&self.defaults, &self.defaults));
        let user = Rc::new(own_sources(&self.user, &self.defaults));
        for name in names {
            let entry = format!("panels/{name}/main.js");
            if user.contains_key(&entry) {
                let loaded = self.load_local(name, &entry, &user, window, cx);
                self.report(&format!("panels/{name}"), loaded);
                if self.panels.contains_key(name) {
                    continue;
                }
            } else {
                self.report(&format!("panels/{name}"), Ok(()));
            }
            match layout::panels(&shipped).get(name.as_str()) {
                Some(manifest) => {
                    let manifest = manifest.ok_or("it has no panel.json".to_string()).and_then(|source| Manifest::parse(source));
                    if let Ok(manifest) = &manifest
                        && manifest.not_yet
                    {
                        // (of those that lie over others or beside them one says so)
                        let says = ["sidebar", "work", "ide", "inspector"].contains(&name.as_str());
                        self.replace_panel(name, says.then(|| (manifest.clone(), Origin::Bundled, Err(NOT_YET.into()))), window, cx);
                        continue;
                    }
                    let view = self.bundled.mount(&shipped, &entry, &json!({ "panel": name }), window, cx).map_err(|error| format!("{error:#}"));
                    let problem = format!("defaults/{entry}");
                    match (&manifest, &view) {
                        (Err(why), _) | (_, Err(why)) => drop(self.problems.insert(problem, why.clone())),
                        _ => drop(self.problems.remove(&problem)),
                    }
                    let Ok(manifest) = manifest else { continue };
                    let shows = self.panels.get(name).is_some_and(|panel| panel.origin == Origin::Bundled && panel.view.is_ok());
                    if view.is_ok() || !shows {
                        self.replace_panel(name, Some((manifest, Origin::Bundled, view)), window, cx);
                    }
                }
                None => self.replace_panel(name, None, window, cx),
            }
        }
    }

    fn replace_panel(&mut self, name: &str, panel: Option<(Manifest, Origin, Result<Entity<ScriptView>, String>)>, window: &mut Window, cx: &mut Context<Self>) {
        self.replaced |= panel.as_ref().is_none_or(|(_, _, view)| view.is_ok());
        let before = match panel {
            Some((manifest, origin, view)) => {
                let provider = if origin == Origin::Bundled { Some(&self.bundled) } else { self.local.as_ref() };
                let timed = view.as_ref().ok().zip(provider).map(|(view, provider)| {
                    let (link, runtime) = (self.link.clone(), provider.runtime().clone());
                    cx.new(|_| TimedPanel { link, name: name.to_string().into(), runtime, view: view.clone(), alone: Cell::default() })
                });
                let shipped_entry = origin == Origin::Bundled
                    || ["main.js", "panel.json"].iter().all(|file| {
                        let path = format!("panels/{name}/{file}");
                        self.user.get(&path).is_none_or(|source| Some(source) == self.defaults.get(&path))
                    });
                self.panels.insert(name.into(), Panel { manifest, origin, shipped_entry, view, timed })
            }
            None => self.panels.remove(name),
        };
        // Retain the shipped presentation even under a personal shadow. Nothing else
        // needs a second view: a placement never mutates a panel or its controller.
        if name == "status_bar" {
            if self.panels.get(name).is_some_and(|p| p.origin == Origin::UserOverride) {
                if before.as_ref().is_some_and(|p| p.origin == Origin::Bundled) {
                    self.shipped_status = before;
                    return;
                }
            } else if let Some(Panel { view: Ok(old), .. }) = self.shipped_status.take() {
                self.bundled.retire(&old, window, cx);
            }
        }
        if let Some(Panel { view: Ok(view), .. }) = before {
            // its form went with it, and the window goes by what it said of that (panels/jobs/form.js)
            if name == "jobs" {
                self.set_ui(Map::from_iter([("job_form".into(), Value::Null)]), cx);
            }
            for provider in std::iter::once(&self.bundled).chain(&self.local) {
                provider.retire(&view, window, cx);
            }
        }
    }

    fn load_local(&mut self, name: &str, entry: &str, sources: &Rc<Sources>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let manifest = format!("panels/{name}/panel.json");
        let manifest = sources.get(&manifest).or(self.defaults.get(&manifest)).ok_or("it needs a panel.json that names its slot: {\"slot\": \"inspector\"}")?;
        let manifest = Manifest::parse(manifest).map_err(|why| format!("panel.json: {why}"))?;
        if self.local.is_none() {
            let provider = Provider::new(Trust::User, &self.defaults, &self.link).map_err(|error| format!("{error:#}"))?;
            self.catch_up(&provider, window, cx);
            self.local = Some(provider);
        }
        let provider = self.local.as_ref().expect("it was just made");
        let view = provider.mount(sources, entry, &json!({ "panel": name }), window, cx).map_err(|error| format!("{error:#}"))?;
        self.replace_panel(name, Some((manifest, Origin::UserOverride, Ok(view))), window, cx);
        Ok(())
    }

    /// Recovery is independent of the core, file watchers and the mutable theme registry.
    /// Keep the bundled controllers (notably Jobs) in place. Don't replace or retire a draft.
    pub fn reset_to_shipped(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.recovering = true;
        self.personal_layout = None;
        self.unplace(window, cx);
        self.options.user_dir = None;
        self._watcher = None;
        self.dragged = None;
        self.user.clear();
        self.themes.clear();
        if let Some(local) = self.local.take() {
            local.runtime().park(&["OverlayState", "MenuState", "PaletteState", "InlineEditState"]);
        }
        let parked = self.parked.get_or_insert_default();
        let mut restore = BTreeSet::new();
        for (name, panel) in self.panels.extract_if(.., |_, panel| panel.origin == Origin::UserOverride) {
            restore.insert(name.clone());
            parked.insert(name, panel);
        }
        (self.layout, self.keys) = self.shipped.clone();
        cx.set_global(ThemeRegistry::builtin());
        apply_theme(deckhand_kit::DEFAULT_THEME, cx.kit().appearance, cx);
        self.set_ui(Map::from_iter([("kit_gallery".into(), Value::Null)]), cx);
        if let Some(status) = self.shipped_status.take() {
            restore.remove("status_bar");
            self.panels.insert("status_bar".into(), status);
        }
        self.load_panels(&restore, window, cx);
        self.replaced = true;
        self.count_generation();
        self.set_traffic_lights(self.titlebar != Titlebar::System, cx);
        cx.emit(ShellEvent::KeysChanged);
        cx.notify();
    }

    // ---- mods ----

    fn runs(&mut self, changes: BTreeMap<String, Option<ModCode>>, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        for (id, next) in changes {
            let next = next.filter(|one| approved(&one.bundle, self.views()));
            let checked = next.map(|mut one| {
                let sources = mod_sources(&one.bundle, one.code);
                deckhand_session::retain_selected(&mut one.bundle, self.views());
                (one.bundle, sources)
            });
            if !reset
                && let Some((bundle, Ok(_))) = &checked
                && let Some(old) = self.mods.get_mut(&id)
                && old.verified
                && same_files(&old.bundle, bundle)
            {
                if old.bundle.manifest == bundle.manifest {
                    continue;
                }
                // Both grants have exactly the same ordinary destinations. A new
                // replacement descriptor must not restart those views or their budget.
                if old.provider.is_some() && approved(&old.bundle, self.shown.views()) && script_panes(&old.bundle).count() != script_panes(bundle).count() {
                    old.bundle.manifest.panes.clone_from(&bundle.manifest.panes);
                    continue;
                }
            }
            if self.link.placed.borrow().as_ref().is_some_and(|(own, _)| own == &id) {
                self.unplace(window, cx);
            }
            self.replaced |= self.mods.remove(&id).is_some_and(|one| one.provider.is_some() || !one.themes.is_empty() || !one.layouts.is_empty());
            self.link.packages.borrow_mut().remove(&id);
            self.link.panes.borrow_mut().retain(|(own, _), _| *own != id);
            self.problems.remove(&format!("mod:{id}"));
            let Some((bundle, sources)) = checked else { continue };
            let mut themes = BTreeMap::new();
            let mut layouts = BTreeMap::new();
            let verified = sources.is_ok();
            if let Ok(files) = &sources {
                for item in bundle.manifest.themes.iter().flatten() {
                    let key = format!("plugin:{id}/{}", item.id);
                    let path = item.file.as_str().strip_prefix("ui/").expect("mod_sources checked the resource path");
                    match readable_theme(&files[path]) {
                        Ok(mut theme) => {
                            theme.name = key.clone().into();
                            themes.insert(key, Arc::new(theme));
                        }
                        Err(why) => {
                            self.problems.insert(format!("mod:{id}"), format!("{key}: {why}"));
                        }
                    }
                }
                for item in bundle.manifest.layouts.iter().flatten() {
                    let path = item.file.as_str().strip_prefix("ui/").expect("mod_sources checked the resource path");
                    match Layout::plugin(&files[path]) {
                        Ok(layout) => {
                            layouts.insert(item.id.to_string(), layout);
                        }
                        Err(why) => {
                            self.problems.insert(format!("mod:{id}"), format!("{}: {why}", item.id));
                        }
                    }
                }
                self.link.packages.borrow_mut().insert(id.clone(), (bundle.package, bundle.generation));
            }
            let scripts = Rc::new(
                sources
                    .unwrap_or_else(|why| {
                        self.problems.insert(format!("mod:{id}"), why);
                        Sources::new()
                    })
                    .into_iter()
                    .filter(|(path, _)| path.ends_with(".js"))
                    .collect(),
            );
            let provider = self.run_mod(&id, &bundle, &scripts, verified, window, cx);
            self.replaced |= provider.is_some() || !themes.is_empty() || !layouts.is_empty();
            self.mods.insert(id, Mod { bundle, verified, themes, layouts, scripts, provider });
        }
        self.mods_slice = views::mods_slice(self.mods.values().filter(|one| one.verified).map(|one| &one.bundle));
        let slice = self.mods_slice.to_string();
        for provider in std::iter::once(&self.bundled).chain(&self.local) {
            provider.call("mods", &slice, window, cx);
        }
        self.count_generation();
        self.show_problems(cx);
        self.redraw_panels(cx);
    }

    /// Mounts only script panes. Data files never become script modules.
    fn run_mod(&mut self, id: &str, bundle: &PluginBundle, sources: &Rc<Sources>, verified: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<Provider> {
        script_panes(bundle).next()?;
        let panes = script_panes(bundle).filter(|(pane, _)| !bundle.manifest.panel_overrides.iter().flatten().any(|o| o.pane.as_str() == *pane));
        let provider = match verified.then(|| Provider::new(Trust::Mod(id.into()), &self.defaults, &self.link)) {
            Some(Ok(provider)) => provider,
            failed => {
                let key = format!("mod:{id}");
                if let Some(Err(why)) = failed {
                    self.problems.insert(key.clone(), format!("{why:#}"));
                }
                let why = &self.problems[&key];
                self.link.panes.borrow_mut().extend(panes.map(|(pane, _)| ((id.into(), pane.into()), Pane::Failed(why.clone().into()))));
                return None;
            }
        };
        self.catch_up(&provider, window, cx);
        for (pane, entry) in panes {
            self.mount_pane(bundle, &provider, sources, (pane, entry), window, cx);
        }
        Some(provider)
    }

    fn mount_pane(&mut self, bundle: &PluginBundle, provider: &Provider, sources: &Rc<Sources>, (pane, entry): (&str, &str), window: &mut Window, cx: &mut Context<Self>) {
        let id = bundle.plugin.to_string();
        let mounted = mod_entry(entry).map_err(anyhow::Error::msg).and_then(|entry| provider.mount(sources, entry, &json!({ "pane": pane }), window, cx));
        let key = (id.clone(), pane.to_string());
        let shown = match mounted {
            Ok(view) => {
                if self.failures.remove(&key).is_some() {
                    report_panel(bundle, pane, None, cx);
                }
                let root = key.clone();
                cx.subscribe(&view, move |shell, view, _: &gpui_shell::view::Rebuilt, cx| {
                    if shell.failures.contains_key(&root) && matches!(shell.link.panes.borrow().get(&root), Some(Pane::View(own)) if *own == view) {
                        shell.rebuilt(&root, cx);
                    }
                })
                .detach();
                Pane::View(view)
            }
            Err(error) => {
                let why = format!("{error:#}");
                self.problems.insert(format!("mod:{id}"), format!("{pane}: {why}"));
                let (_, _, n) = self.failures.entry(key.clone()).or_insert((bundle.package, bundle.generation, 0));
                *n = n.saturating_add(1);
                report_panel(bundle, pane, Some(&why), cx);
                Pane::Failed(why.into())
            }
        };
        self.link.panes.borrow_mut().insert(key, shown);
    }

    /// A panel may show any mod's pane, or hold the place of one.
    fn redraw_panels(&self, cx: &mut Context<Self>) {
        for panel in self.panels.values() {
            if let Ok(view) = &panel.view {
                view.update(cx, |_, cx| cx.notify());
            }
        }
        cx.notify();
    }

    // ---- failures ----

    /// `view`: the panel's own or the pane's, whichever view of it failed.
    pub(crate) fn script_failed(&mut self, origin: Origin, view: Option<EntityId>, message: String, cx: &mut Context<Self>) {
        let is = |own: &Entity<ScriptView>| Some(own.entity_id()) == view;
        let name = match &origin {
            Origin::Mod(id) => self.link.panes.borrow().iter().find(|((own, _), pane)| own == id && matches!(pane, Pane::View(own) if is(own))).map(|((_, pane), _)| pane.clone()),
            _ => self.panels.iter().find(|(_, panel)| panel.view.as_ref().is_ok_and(is)).map(|(name, _)| name.clone()),
        };
        match (&origin, &name) {
            (Origin::UserOverride, Some(name)) => self.report(&format!("panels/{name}"), Err(message.clone())),
            (Origin::Mod(id), _) => {
                // A queued callback from a previous root cannot speak for its successor.
                let Some(pane) = &name else { return };
                self.failed_root(id, pane, &message, cx);
                self.problems.insert(format!("mod:{id}"), message.clone());
                let why = "It took too long, again and again. It runs again when it is reloaded.";
                if let Some(one) = self.mods.get_mut(id)
                    && one.provider.as_ref().is_some_and(Provider::is_out)
                {
                    one.provider = None;
                    for ((own, _), pane) in self.link.panes.borrow_mut().iter_mut() {
                        if own == id {
                            *pane = Pane::Failed(why.into());
                        }
                    }
                    self.redraw_panels(cx);
                }
            }
            (_, Some(name)) => drop(self.problems.insert(format!("defaults/panels/{name}/main.js"), message.clone())),
            _ => {}
        }
        self.show_problems(cx);
        cx.emit(ShellEvent::ScriptFailed(Failure { origin, name, message }));
    }

    /// What is wrong now, by file or script.
    pub fn problems(&self) -> &BTreeMap<String, String> {
        &self.problems
    }

    /// The panels see them as `ui.problems`.
    fn show_problems(&mut self, cx: &mut Context<Self>) {
        let problems: Value = self.problems.iter().map(|(name, message)| json!({ "name": name, "message": message })).collect();
        if self.link.ui.borrow().get("problems").unwrap_or(&json!([])) != &problems {
            self.merge_ui(Map::from_iter([("problems".to_string(), problems)]), None, cx);
        }
    }

    // ---- for the window around it ----

    /// The shortcuts now, for `menubar::install`.
    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    /// The window's overlay stack, for dialogs drawn in Rust.
    pub fn overlays(&self) -> &Entity<Overlays> {
        &self.overlays
    }

    /// Whether ⌘K's palette is open.
    pub fn palette_open(&self) -> bool {
        self.is_on("ui.palette_open")
    }

    /// Whether Settings is open by its key, its menu item or its row.
    pub fn settings_open(&self) -> bool {
        self.is_on("ui.settings_open")
    }

    /// Whether the layout has `slot` over the whole window now, with a panel in it.
    pub fn slot_covers(&self, slot: &str) -> bool {
        if slot == "kit_gallery" && self.host_gallery() {
            return self.is_on("ui.kit_gallery");
        }
        self.panels.values().any(|panel| panel.manifest.slot == slot) && self.layout.covers(slot, &|path| self.look(path))
    }

    fn is_on(&self, path: &str) -> bool {
        self.look(path) == Some(Value::Bool(true))
    }

    /// What the user is at, as the panels name it: `jobs:new`, `atlas:chat`.
    fn focus(&self) -> &str {
        self.views().navigation.as_ref().and_then(|it| it.focus.as_ref()).map_or("", |focus| focus.as_str())
    }

    fn left_tab(&self) -> Option<LeftTab> {
        self.views().desk.as_ref().map(|desk| desk.left_tab)
    }

    /// Whether a page (Jobs, Mods, Atlas, Services) is over the work: what opens each, as their `isOpen` in
    /// `window/defaults/panels` have it. Atlas's chat is no page: it is Home's tab, on screen while Home is.
    pub fn canvas_page_open(&self) -> bool {
        let focus = self.focus();
        let jobs_dismissed = self.is_on("ui.jobs_dismissed");
        (!jobs_dismissed && focus.starts_with("jobs"))
            || (focus != "atlas:chat" && ["services", "atlas"].iter().any(|page| focus.starts_with(page)))
            || ["ui.jobs_open", "ui.plugins_open", "ui.atlas_open"].into_iter().any(|path| self.is_on(path))
            || matches!(self.left_tab(), Some(LeftTab::Services | LeftTab::Plugins))
            || (!jobs_dismissed && matches!(self.left_tab(), Some(LeftTab::Jobs | LeftTab::AllJobs)))
    }

    /// Whether something of the panels' own is over the tabs: a page, or Settings, Fleet or Usage.
    pub fn page_open(&self) -> bool {
        self.canvas_page_open() || self.is_on("ui.settings_open") || ["settings", "fleet", "usage"].iter().any(|page| self.focus().starts_with(page))
    }

    /// The menu item for what the window shows now, as View › Mode has them: a page, the project's files
    /// beside the tabs, or the tabs alone. "" for what is none of those (Atlas and Services).
    pub fn mode(&self) -> &'static str {
        let (left, focus) = (self.left_tab(), self.focus());
        let jobs_dismissed = self.is_on("ui.jobs_dismissed");
        if self.is_on("ui.settings_open") || focus.starts_with("settings") {
            "settings_tab"
        } else if let Some((_, item)) = [
            // what was just asked for, what the core says, and what a button opened: a page that goes takes its
            // `ui` flag along a moment later
            (self.is_on("ui.jobs_pending"), "show_jobs"),
            (self.is_on("ui.plugins_pending"), "show_mods"),
            (!jobs_dismissed && matches!(left, Some(LeftTab::Jobs | LeftTab::AllJobs)), "show_jobs"),
            (left == Some(LeftTab::Plugins), "show_mods"),
            ((!jobs_dismissed && focus.starts_with("jobs")) || self.is_on("ui.jobs_open"), "show_jobs"),
            (self.is_on("ui.plugins_open"), "show_mods"),
        ]
        .into_iter()
        .find(|(shown, _)| *shown)
        {
            item
        } else if self.page_open() {
            ""
        } else if self.is_on("ui.ide_open") {
            "show_files"
        } else {
            "show_sessions"
        }
    }

    /// Whether the Usage dialog is open (`askers`, window/defaults/panels/modals/main.js).
    pub fn usage_open(&self) -> bool {
        self.is_on("ui.usage_open") || self.focus() == "usage"
    }

    /// Whether the user wants the inspector, and there is a thing on screen to inspect.
    fn inspector_shown(&self) -> bool {
        self.is_on("navigation.right_open") && !self.canvas_page_open() && self.views().desk.as_ref().is_some_and(|desk| desk.session.is_some() || desk.project.is_some() || desk.atlas_open)
    }

    /// Whether a panel's dropdown is open. Its list is over the window, and none of [`Self::overlays`].
    pub fn select_open(&self, cx: &App) -> bool {
        self.link.window.get().is_some_and(|window| cx.try_global::<OpenSelects>().is_some_and(|open| open.has(window.window_id())))
    }

    /// Whose each thing on screen is that is not the window's own, and where: for
    /// `ProtectedHostLayer::set_origin_labels`.
    pub fn origin_labels(&self) -> Vec<(Origin, Bounds<Pixels>)> {
        self.link.marks.borrow().values().cloned().collect()
    }

    /// The size of the panel the tabs are in, as it was last drawn: what its panes share.
    pub fn work_size(&self) -> Option<Size<Pixels>> {
        self.link.work.get()
    }

    /// The room that is left of [`Self::work_size`] for the tab of a session with no other. Of one that is not
    /// there yet too: the inspector, or the rail in its place, comes with it.
    pub fn room_of_one(&self) -> Option<Size<Pixels>> {
        // (HEADER and STRIP in window/defaults/panels/work/main.js, WIDTH in its rail.js, and a line beside each)
        const OVER: f32 = 45.0 + 36.0;
        const RAIL: f32 = 48.0 + 1.0;
        let beside = match self.is_on("navigation.right_open") {
            false => RAIL,
            true if self.inspector_shown() => 0.0,
            true => self.layout.width_of("inspector", &|path| self.look(path)).map_or(0.0, |width| width + 1.0),
        };
        let left = |all: Pixels, less: f32| px((f32::from(all) - less).max(0.0));
        self.work_size().map(|all| Size { width: left(all.width, beside), height: left(all.height, OVER) })
    }

    /// What is on screen, for tests and `deckhand shot`'s log.
    pub fn state(&self) -> Value {
        let panels = self.panels.iter().map(|(name, panel)| (name.clone(), json!({ "slot": panel.manifest.slot, "user": panel.origin == Origin::UserOverride, "error": panel.view.as_ref().err() })));
        let mods = self.mods.iter().map(|(id, one)| (id.clone(), json!({ "hash": one.bundle.package, "running": one.provider.is_some() })));
        json!({ "layout": self.layout.name, "panels": Map::from_iter(panels), "mods": Map::from_iter(mods), "problems": self.problems, "ui": &*self.link.ui.borrow() })
    }

    /// Only the interactive macOS window draws behind its titlebar. In fullscreen AppKit
    /// restores the system bar and takes the buttons out of the content again.
    pub fn integrate_titlebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_traffic_lights(!window.is_fullscreen(), cx);
        cx.observe_window_bounds(window, |this, window, cx| {
            let visible = !window.is_fullscreen();
            if visible != (this.titlebar != Titlebar::System) {
                this.set_traffic_lights(visible, cx);
            }
        })
        .detach();
    }

    fn set_traffic_lights(&mut self, visible: bool, cx: &mut Context<Self>) {
        // An older override might put anything in the corner. Never change its origin or
        // rely on a panel-provided flag to decide where the host reserves space.
        let next = if !visible {
            Titlebar::System
        } else if self.layout == self.shipped.0
            && matches!(self.panels_in("sidebar").as_slice(), [(name, panel)] if *name == "sidebar" && panel.view.is_ok() && panel.shipped_entry)
            && ["work", "ide", "overlays"].iter().all(|name| self.panels.get(*name).is_some_and(|panel| panel.manifest.slot == *name && panel.view.is_ok() && panel.shipped_entry))
            && self.panels.values().filter(|panel| matches!(panel.manifest.slot.as_str(), "work" | "ide" | "overlays")).all(|panel| panel.shipped_entry)
        {
            Titlebar::Bridge
        } else {
            Titlebar::Inset
        };
        if next != self.titlebar {
            self.titlebar = next;
            let inset = if next == Titlebar::Bridge { json!(f32::from(LIGHTS_WIDTH)) } else { Value::Null };
            self.set_ui(Map::from_iter([("traffic_lights".into(), inset)]), cx);
            cx.notify();
        }
    }

    // ---- drawing ----

    /// `row`: the side of it that is dragged when it is in one, the side of the column that grows.
    fn draw(&self, node: &Node, row: Option<Side>, cx: &Context<Self>) -> Option<AnyElement> {
        let look = |path: &str| self.look(path);
        let size = node.room(&look)?;
        let resized = row.zip(node.bound()).filter(|(_, (from, ..))| node.shown(&look) && resizes(from));
        let size = match (&self.dragged, resized) {
            (Some(dragged), Some((_, (from, ..)))) if dragged.from == from => Some(dragged.width),
            _ => size,
        };
        let fixed = size.is_some() || node.grow;
        let content = self.content(node, fixed, cx)?;
        // (what does not fit in a column is not drawn over the one beside it)
        let content = if fixed && row.is_some() { div().size_full().overflow_hidden().child(content).into_any_element() } else { content };
        // Paint the drag surface first: controls, resize grips and overlays get first refusal
        // on the press. A held pointer crossing the bar must never start a window move.
        let this = div().relative().min_w_0().min_h_0();
        let this = if self.titlebar == Titlebar::Bridge {
            let drag = titlebar_drag().absolute().top_0().left_0().w_full();
            match node.kind() {
                Kind::Slot("update_bar") => this.child(drag.h_full()),
                Kind::Row(_) => this.child(drag.h(LIGHTS_HEIGHT).bg(cx.kit().palette().title_gradient())),
                _ => this,
            }
        } else {
            this
        };
        let this = this.child(content);
        let this = match (node.grow, row) {
            (true, Some(_)) => this.flex_1().min_w(px(GROW_MIN)),
            (true, None) => this.flex_1(),
            // (in a small window the columns give way to the one that grows)
            (false, Some(_)) if resized.is_some() => this.flex_grow_0().flex_shrink(1.),
            (false, _) => this.flex_none(),
        };
        let this = match (size, row.is_some()) {
            (Some(size), true) => this.w(px(size)).h_full(),
            (Some(size), false) => this.h(px(size)).w_full(),
            (None, true) => this.h_full(),
            (None, false) => this.w_full(),
        };
        let this = match node.kind() {
            // Only the drawers' own controls constrain them. The window title spans columns.
            Kind::Slot("sidebar") if self.titlebar == Titlebar::Bridge && node.shown(&look) => this.min_w(px(144.)), // kit-lint-allow: no-raw-size (New and Atlas)
            Kind::Slot("ide" | "inspector") if self.titlebar == Titlebar::Bridge => this.min_w(px(56.)),             // kit-lint-allow: no-raw-size (keep drawer controls reachable)
            // The banner takes zero height when empty, so leave its height intrinsic.
            Kind::Slot("update_bar") if self.titlebar == Titlebar::Bridge => this.pl(TITLE_WIDTH).bg(cx.kit().palette().bg.panel.hsla()),
            _ => this,
        };
        let Some((side, bound)) = resized else { return Some(this.into_any_element()) };
        Some(self.resizable(this, side, bound, cx).into_any_element())
    }

    /// `column` with a grip on its `side`: dragged, its width follows; clicked twice, it is as at first.
    fn resizable(&self, column: Div, side: Side, (from, default, [min, max]): (&str, f32, [f32; 2]), cx: &Context<Self>) -> Div {
        let from = from.to_string();
        let (own, reset) = (from.clone(), from.clone());
        let grip = div()
            .id(SharedString::from(format!("resize:{from}")))
            .absolute()
            .top_0()
            .when(self.titlebar == Titlebar::Bridge, |grip| grip.top(LIGHTS_HEIGHT))
            .bottom_0()
            .w(px(GRIP))
            .map(|this| if side == Side::Right { this.right(px(-1.)) } else { this.left(px(-1.)) })
            .cursor_col_resize()
            .occlude()
            .on_drag(ColumnDrag(from), |_, _, _, cx| cx.new(|_| Empty))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        this.drag_to(&reset, default, cx);
                        this.let_go(cx);
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)));
        let moved = cx.listener(move |this, event: &DragMoveEvent<ColumnDrag>, _, cx| {
            if event.drag(cx).0 == own {
                let x = event.event.position.x;
                let width = if side == Side::Right { x - event.bounds.left() } else { event.bounds.right() - x };
                this.drag_to(&own, f32::from(width).round().clamp(min, max), cx);
            }
        });
        column.on_drag_move(moved).child(grip)
    }

    fn drag_to(&mut self, from: &str, width: f32, cx: &mut Context<Self>) {
        self.dragged = Some(Dragged { from: from.into(), width, was: self.look(from), held: true });
        cx.notify();
    }

    /// The width it was dragged to is kept: by the core, or in the window's own state.
    fn let_go(&mut self, cx: &mut Context<Self>) {
        let Some(dragged) = self.dragged.as_mut().filter(|d| d.held) else { return };
        dragged.held = false;
        let (from, width) = (dragged.from.clone(), dragged.width);
        let was = self.look(&from);
        self.dragged.as_mut().expect("it was there").was = was;
        match from.split_once('.') {
            Some(("ui", field)) => self.set_ui(Map::from_iter([(field.into(), width.into())]), cx),
            _ => {
                let of = |field| (from == field).then_some(width as u32);
                let layout =
                    ViewLayout { left_width: of("navigation.left_width"), right_width: of("navigation.right_width"), left_open: None, right_open: None, drawer_width: None, drawer_pinned: None };
                // (nobody waits for its end: no script's request is 0)
                self.api.clone().send(0, Request::Command { origin: Origin::Bundled, command: Box::new(Command::from(layout)) }, cx);
            }
        }
    }

    /// What is in `node`, as large as the place it is given.
    fn content(&self, node: &Node, fixed: bool, cx: &Context<Self>) -> Option<AnyElement> {
        if matches!(node.kind(), Kind::Slot("status_bar"))
            && let Some(status) = self.status(fixed, cx)
        {
            return Some(status);
        }
        Some(match node.kind() {
            Kind::Slot(slot) if node.is_stacked() => div().relative().size_full().children(self.stacked(slot, cx)?).into_any_element(),
            Kind::Slot(slot) => self.slot(slot, fixed, cx)?,
            Kind::Row(nodes) => {
                let line = || div().flex_none().w(px(1.)).when(self.titlebar == Titlebar::Bridge, |line| line.mt(LIGHTS_HEIGHT)).bg(cx.kit().palette().border.subtle.hsla()).into_any_element();
                let grows = nodes.iter().position(|node| node.grow).unwrap_or(nodes.len());
                let columns = nodes.iter().enumerate().filter_map(|(i, node)| self.draw(node, Some(if i < grows { Side::Right } else { Side::Left }), cx));
                let lined = columns.enumerate().flat_map(|(i, column)| (i > 0).then(line).into_iter().chain([column]));
                div().size_full().flex().flex_row().children(lined).into_any_element()
            }
            Kind::Column(nodes) => div().size_full().flex().flex_col().children(nodes.iter().filter_map(|node| self.draw(node, None, cx))).into_any_element(),
        })
    }

    /// The shipped layout already anchors these. No other layout controls their position
    /// or visibility, even if it has no work area, or puts a tiny one under another layer.
    fn host_layer(&self, name: &str, panel: &Panel) -> bool {
        panel.origin == Origin::Bundled
            && (matches!(name, "plugins" | "services" | "atlas") || matches!(panel.manifest.slot.as_str(), "overlays" | "kit_gallery" | "update_bar"))
            && self.layout != self.shipped.0
    }

    fn host_gallery(&self) -> bool {
        self.panels.get("kit_gallery").is_some_and(|panel| self.host_layer("kit_gallery", panel))
    }

    /// The panels of a slot, in their order.
    fn panels_in(&self, slot: &str) -> Vec<(&String, &Panel)> {
        let mut panels: Vec<_> = self.panels.iter().filter(|(name, panel)| panel.manifest.slot == slot && !self.host_layer(name, panel)).collect();
        panels.sort_by_key(|(name, panel)| (panel.manifest.order, *name));
        panels
    }

    /// The panels of a slot, each over the last and as large as what they are in, `None` without any.
    fn stacked(&self, slot: &str, cx: &App) -> Option<impl Iterator<Item = Div>> {
        let panels = self.panels_in(slot);
        (!panels.is_empty()).then(|| panels.into_iter().map(|(name, panel)| div().absolute().inset_0().child(self.panel(name, panel, true, cx))))
    }

    /// The panels of a slot in a column, `None` without any.
    fn slot(&self, slot: &str, fixed: bool, cx: &App) -> Option<AnyElement> {
        let panels = self.panels_in(slot);
        if panels.is_empty() {
            return None;
        }
        let panels = panels.into_iter().map(|(name, panel)| {
            div().relative().w_full().min_h_0().child(self.panel(name, panel, fixed, cx)).map(|this| match panel.manifest.height {
                Some(height) => this.flex_none().h(px(height)),
                None if fixed => this.flex_1(),
                None => this.flex_none(),
            })
        });
        Some(div().flex().flex_col().when(fixed, |this| this.size_full()).children(panels).into_any_element())
    }

    /// Tells the recorder whose each view is, and what the tabs are called.
    fn note_inspected(&self, recorder: &InspectRecorder) {
        let panels = self.panels.iter().map(|(name, panel)| (name.as_str(), panel)).chain(self.shipped_status.iter().map(|p| ("status_bar", p)));
        let panels = panels.filter_map(|(name, panel)| Some((panel.view.as_ref().ok()?.entity_id(), PanelMeta::new(&panel.origin, name))));
        // The public destinations omit replacements. Inspect the actual verified entry instead.
        let panes = self.link.panes.borrow();
        let panes = panes.iter().filter_map(|((id, pane), shown)| {
            let Pane::View(view) = shown else { return None };
            let (_, entry) = script_panes(&self.mods.get(id)?.bundle).find(|(own, _)| *own == pane)?;
            Some((view.entity_id(), PanelMeta::new(&Origin::Mod(id.clone()), entry)))
        });
        recorder.note(panels.chain(panes), TabNames::of(self.views()));
    }

    /// The core needs the work size for splits. Headers need the actual column edge, not its
    /// requested width: the layout may have squeezed a drawer to keep the work usable.
    fn measured(&self, panel: AnyElement, work: bool) -> AnyElement {
        let link = self.link.clone();
        let integrated = self.titlebar == Titlebar::Bridge;
        let size = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            if work && link.work.replace(Some(bounds.size)) != Some(bounds.size) {
                link.tell_in(cx, |_, cx| cx.emit(ShellEvent::WorkResized));
            }
            let overlap = if integrated && bounds.top() < LIGHTS_HEIGHT { (TITLE_WIDTH - bounds.left()).max(px(0.)) } else { px(0.) };
            let key = if work { "title_inset" } else { "title_over_ide" };
            let width = f32::from(overlap).ceil() as u64;
            if link.ui.borrow().get(key).and_then(Value::as_u64).unwrap_or(0) != width {
                link.tell_in(cx, move |shell, cx| shell.set_ui(Map::from_iter([(key.into(), width.into())]), cx));
            }
        };
        div().relative().size_full().child(panel).child(canvas(size, |_, _, _, _| {}).absolute().inset_0().size_full()).into_any_element()
    }

    /// `fixed`: its size is not its own to say, so it is drawn again only when it or its size changed.
    fn panel(&self, name: &str, panel: &Panel, fixed: bool, cx: &App) -> AnyElement {
        let drawn = match (&panel.timed, &panel.view) {
            (Some(timed), _) => {
                timed.read(cx).alone.set(fixed);
                match fixed {
                    true if InspectRecorder::is_active(cx) => Fresh::new(timed.clone()).into_any_element(),
                    true => AnyView::from(timed.clone()).cached(StyleRefinement::default().size_full()).into_any_element(),
                    false => timed.clone().into_any_element(),
                }
            }
            (None, Err(why)) if why == NOT_YET => components::problem("Not available yet", why.clone()),
            (None, view) => components::problem(format!("The panel {name} could not start"), view.as_ref().err().cloned().unwrap_or_default()),
        };
        let drawn = if matches!(name, "work" | "ide") { self.measured(drawn, name == "work") } else { drawn };
        match &panel.origin {
            Origin::Bundled => drawn,
            origin => Marked { link: self.link.clone(), key: SharedString::from(format!("panel:{name}")), origin: origin.clone(), child: drawn }.into_any_element(),
        }
    }
}

/// Kit buttons and focusable controls claim their mouse-down before the header sees it.
fn press_titlebar(event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    if window.default_prevented() || window.is_fullscreen() {
        return;
    }
    cx.stop_propagation();
    if event.click_count == 2 {
        window.titlebar_double_click();
    } else {
        window.start_window_move();
    }
}

fn titlebar_drag() -> Div {
    div().on_mouse_down(MouseButton::Left, press_titlebar)
}

/// A page stacked over Work stops mouse events at its edge. Handle its header first.
/// Use the page's own bounds so a banner above it never shifts the hit target.
pub(crate) fn workspace_frame() -> Div {
    div().relative().size_full().when(cfg!(target_os = "macos"), |frame| frame.child(titlebar_drag().absolute().top_0().left_0().w_full().h(LIGHTS_HEIGHT)))
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, t) = (cx.kit().palette(), cx.kit().typography());
        self.followed = self.fields();
        let look = |path: &str| self.look(path);
        let layers = self.layout.layers.iter().filter(|node| node.shown(&look)).filter_map(|node| match node.kind() {
            // (they are over the window, not beside each other)
            Kind::Slot(slot) if slot != "status_bar" => self.stacked(slot, cx).map(|each| div().absolute().inset_0().children(each).into_any_element()),
            _ => self.content(node, true, cx).map(|content| div().absolute().inset_0().child(content).into_any_element()),
        });
        let mut host: Vec<_> = self.panels.iter().filter(|(name, panel)| self.host_layer(name, panel)).collect();
        host.sort_by_key(|(name, panel)| (panel.manifest.order, *name));
        let at = |slot: &str| host.iter().filter(|(_, panel)| panel.manifest.slot == slot).map(|(name, panel)| div().absolute().inset_0().child(self.panel(name, panel, true, cx))).collect::<Vec<_>>();
        let mut root = div().relative().size_full().bg(p.bg.base.hsla()).text_color(p.text.primary.hsla()).text_size(px(t.md));
        let content = self.content(&self.layout.root, true, cx);
        if host.is_empty() {
            root = root.children(content).children(layers);
        } else {
            // Reserve real space for reconnect and update controls. Management pages
            // cover the content, not that bar. The gallery and dialogs go over both.
            let bars = host.iter().filter(|(_, p)| p.manifest.slot == "update_bar").map(|(name, p)| div().flex_none().w_full().child(self.panel(name, p, false, cx)));
            let body = div().relative().flex_1().min_h_0().w_full().overflow_hidden().children(content).children(layers).children(at("work"));
            root = root.flex().flex_col().children(bars).child(body).when(self.is_on("ui.kit_gallery"), |r| r.children(at("kit_gallery"))).children(at("overlays"));
        }
        let inset = self.titlebar == Titlebar::Inset || self.titlebar == Titlebar::Bridge && self.slot_covers("kit_gallery");
        let root = if inset {
            let drag = titlebar_drag().flex_none().w_full().h(LIGHTS_HEIGHT);
            div().size_full().flex().flex_col().bg(p.bg.panel.hsla()).child(drag).child(root.flex_1().min_h_0())
        } else {
            root
        };
        // (what is in it hears of a drop first, and what is over it, as a dialog, lets none through)
        let root = root.on_drop(cx.listener(|_, dropped: &ExternalPaths, _, cx| cx.emit(ShellEvent::Dropped(dropped.paths().to_vec()))));
        let root = root.into_any_element();
        if !InspectRecorder::is_active(cx) {
            return root;
        }
        self.note_inspected(cx.global::<InspectRecorder>());
        InspectFrameReset(root).into_any_element()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// Whether a column's width can be set where it is read: by `view.layout`, or in the window's own state.
fn resizes(from: &str) -> bool {
    from.starts_with("ui.") || matches!(from, "navigation.left_width" | "navigation.right_width")
}

pub(crate) fn key_sources(files: &Sources) -> impl Iterator<Item = &str> {
    keys::files().into_iter().filter_map(|name| files.get(&name).map(String::as_str))
}

/// A theme by its file's name without `.json`: `themes/mine`.
pub(crate) fn check_theme(name: &str, source: &str) -> Result<(), String> {
    let theme = readable_theme(source)?;
    let own = name.trim_start_matches("themes/");
    if own.starts_with("plugin:") {
        return Err("plugin theme names are reserved".into());
    }
    if theme.name != own { Err(format!("its `name` is {:?}; it must be {own:?}, as the file's", theme.name)) } else { Ok(()) }
}

fn readable_theme(source: &str) -> Result<DeckhandTheme, String> {
    let theme = DeckhandTheme::from_json(source).map_err(|error| error.to_string())?;
    for appearance in ThemeAppearance::ALL {
        if let Some(c) = deckhand_kit::contrast::audit(theme.palette(appearance))?.into_iter().find(|c| !c.passes()) {
            return Err(format!("{}: {} contrast is {:.2}; needs {}", appearance.name(), c.what, c.ratio, c.required));
        }
    }
    Ok(theme)
}

/// Match the approved contributions, not what the pending version would add.
fn approved(bundle: &PluginBundle, views: &Views) -> bool {
    let Some(adds) = views.plugins.as_ref().and_then(|p| p.0.get(&bundle.plugin)).and_then(|row| row.about.adds.as_ref()) else { return false };
    let spec = &bundle.manifest;
    let overrides = spec.panel_overrides.iter().flatten().next().is_some();
    let display = overrides || adds.panes.iter().any(|p| p.kind == PaneKind::Panel) || spec.themes.iter().flatten().next().is_some() || spec.layouts.iter().flatten().next().is_some();
    deckhand_session::plugin_is_live(bundle, views)
        && spec.api == 1
        && spec.panes.iter().flatten().filter(|p| !spec.panel_overrides.iter().flatten().any(|s| s.pane == p.id)).eq(adds.panes.iter())
        && spec.panel_overrides.iter().flatten().all(|s| {
            let mut panes = spec.panes.iter().flatten().filter(|p| p.id == s.pane);
            s.panel.as_str() == "status_bar" && panes.next().is_none_or(|p| p.kind == PaneKind::Panel && p.entry.as_ref().is_some_and(|e| mod_entry(e.as_str()).is_ok())) && panes.next().is_none()
        })
        && spec.panel_overrides.iter().flatten().count() <= 1
        && spec.themes == adds.themes
        && spec.layouts == adds.layouts
        && spec.panel_overrides == adds.panel_overrides
        && (!display || bundle.capabilities.contains(&PluginCapability::Display))
        && (!overrides || bundle.capabilities.contains(&PluginCapability::UiOverride))
}

/// Whether it is a path from a root, as the core writes them: none that is another way to say one.
fn is_path(path: &str) -> bool {
    !path.contains(['\\', '\0', ':']) && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// A pane's `entry` is a path in the mod (`ui/main.js`), its files' are in the mod's `ui/`.
fn mod_entry(entry: &str) -> Result<&str, String> {
    entry.strip_prefix("ui/").filter(|path| path.ends_with(".js") && is_path(path)).ok_or_else(|| format!("its entry {entry:?} is not a .js file in the mod's ui/"))
}

/// The panes of a mod that are scripts: the id and the entry of each.
fn script_panes(bundle: &PluginBundle) -> impl Iterator<Item = (&str, &str)> {
    let panes = bundle.manifest.panes.iter().flatten().filter(|pane| pane.kind == PaneKind::Panel);
    panes.filter_map(|pane| Some((pane.id.as_str(), pane.entry.as_ref()?.as_str())))
}

/// Channel numbers are transport details: a repeat must not reset a provider's budgets.
fn same_files(a: &PluginBundle, b: &PluginBundle) -> bool {
    a.package == b.package
        && a.generation == b.generation
        && a.files.len() == b.files.len()
        && a.files.iter().zip(&b.files).all(|(x, y)| x.path == y.path && x.code.bytes == y.code.bytes && x.code.hash == y.code.hash)
}

/// Verify every announced source before parsing any of them, even on a same-run refresh.
fn mod_sources(bundle: &PluginBundle, code: Vec<String>) -> Result<Sources, String> {
    let spec = &bundle.manifest;
    let resources = spec.themes.iter().flatten().map(|t| &t.file).chain(spec.layouts.iter().flatten().map(|l| &l.file));
    let mut required = BTreeSet::new();
    for file in resources {
        let Some(path) = file.as_str().strip_prefix("ui/").filter(|p| p.ends_with(".json") && is_path(p)) else { return Err(format!("{file} is not a UI resource")) };
        required.insert(path);
    }
    let mut sources = Sources::new();
    let mut code = code.into_iter();
    for file in &bundle.files {
        let path = &file.path;
        if !is_path(path) || (!path.ends_with(".js") && !required.remove(path.as_str())) || sources.contains_key(path) {
            return Err(format!("{path:?} is not a path in the mod's ui/ or was repeated"));
        }
        let source = code.next().ok_or_else(|| format!("{path} did not come"))?;
        if source.contains('\0') || source.len() as u64 != file.code.bytes.get() || sha2::Sha256::digest(&source)[..] != file.code.hash.0 {
            return Err(format!("{path} is not the file that was approved"));
        }
        sources.insert(path.clone(), source);
    }
    for (_, entry) in script_panes(bundle) {
        if let Ok(path) = mod_entry(entry)
            && !sources.contains_key(path)
        {
            return Err(format!("{path} did not come"));
        }
    }
    if !required.is_empty() || code.next().is_some() {
        return Err("The UI files do not match the manifest".into());
    }
    Ok(sources)
}

#[cfg(test)]
impl Shell {
    /// What the window's own scripts and the elements made from them have taken so far.
    pub(crate) fn script_time(&self) -> Duration {
        self.bundled.script_time()
    }

    pub(crate) fn panel_view(&self, name: &str) -> Result<Entity<ScriptView>, String> {
        self.panels.get(name).ok_or("no such panel")?.view.clone()
    }

    /// How often the mod was stopped, `None` when it does not run.
    pub(crate) fn strikes(&self, mod_id: &str) -> Option<u32> {
        Some(self.mods.get(mod_id)?.provider.as_ref()?.strikes())
    }

    pub(crate) fn pane(&self, mod_id: &str, pane: &str) -> Option<Pane> {
        self.link.panes.borrow().get(&(mod_id.into(), pane.into())).cloned()
    }
}
