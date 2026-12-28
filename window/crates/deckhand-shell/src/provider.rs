//! One provider's scripts: a QuickJS runtime of its own, under its own limits, with only the host
//! functions its trust allows.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use deckhand_kit::{ACTIONS, ActionSpec, Toast};
use deckhand_protocol::{number::Count, text::Sha256};
use gpui_kit::{AnyElement, AnyWindowHandle, App, AppContext as _, Entity, EntityId, IntoElement as _, Pixels, SharedString, Size, WeakEntity, Window};
use gpui_shell::{
    Capabilities, ComponentArgs, EmbedOptions, HostError, HostModule, HostResult, HostValue, ScopePhase, ScriptBudgets, ScriptError, ScriptView, ShellRuntime,
    anyhow::{self, Context as _},
    policy::Policy,
};
use serde_json::{Map, Value, json};

use crate::{
    components, inspect,
    shell::Shell,
    stamps,
    surface::{Finds, HostApi, Marked, Marks, SurfaceKind, SurfaceMount},
    telemetry::{Telemetry, Timing},
    trust::{self, Call, End, No, Origin, Trust},
};

/// The files of an application or a folder: a path from its root to its source.
pub(crate) type Sources = BTreeMap<String, String>;

const MODULE: &str = "deckhand_host";
const DECKHAND_JS: &str = include_str!("js/deckhand.js");
/// Actions of the window's that write to the user's files by themselves, start a core, take the view from whoever has it, or
/// put another session holder in place.
const BY_HAND: [&str; 4] = ["undo_replace", "connect_again", "take_back", "restart_session_holder"];
/// What only the window's own and the user's panels can import.
const SURFACES_JS: &str = "\nexport { ModSlot, Surface } from \"deckhand_host\";\n";

const MOD_HEAP: usize = 64 << 20;
const MOD_BUDGETS: ScriptBudgets = ScriptBudgets { render: Duration::from_millis(100), event: Duration::from_millis(250), load: Duration::from_millis(500) };
/// A panel's own mistake must not hang the window either.
const PANEL_HEAP: usize = 512 << 20;
const PANEL_BUDGETS: ScriptBudgets = ScriptBudgets { render: Duration::from_millis(500), event: Duration::from_secs(2), load: Duration::from_secs(5) };
#[cfg(test)]
thread_local! {
    /// In a test with many loops a panel's events end as soon as a mod's. (What a panel's own time is, is for
    /// `what_a_selector_throws_is_said_short`.)
    pub static PANELS_LOOP: Cell<bool> = const { Cell::new(false) };
}

fn budgets(trust: &Trust) -> ScriptBudgets {
    #[cfg(test)]
    if PANELS_LOOP.get() {
        return ScriptBudgets { event: MOD_BUDGETS.event, ..PANEL_BUDGETS };
    }
    if trust.is_mod() { MOD_BUDGETS } else { PANEL_BUDGETS }
}

/// A mod stopped this often is not run again until its files change.
const STRIKES: u32 = 3;

/// A script's failure, for the problems list and the log.
#[derive(Clone, PartialEq, Debug)]
pub struct Failure {
    pub origin: Origin,
    /// The panel or the mod's pane, when it is known which.
    pub name: Option<String>,
    /// What was thrown, then its stack.
    pub message: String,
}

/// What the providers' host functions reach: the window around them, and the shell.
pub(crate) struct Link {
    pub api: Rc<dyn HostApi>,
    pub shell: RefCell<WeakEntity<Shell>>,
    pub window: Cell<Option<AnyWindowHandle>>,
    pub ui: RefCell<Map<String, Value>>,
    /// The mods' panes that are scripts, by mod and pane.
    pub panes: RefCell<HashMap<(String, String), Pane>>,
    /// The presentation root is never also an ordinary ModSlot destination.
    pub placed: RefCell<Option<(String, String)>>,
    /// The package of each mod that runs: what the core is told of who asks.
    pub packages: RefCell<HashMap<String, (Sha256, Count)>>,
    pub marks: Marks,
    /// The size of the panel `work`, once it is drawn.
    pub work: Cell<Option<Size<Pixels>>>,
    /// Commands without their result yet.
    waiting: RefCell<HashMap<u64, Waiting>>,
    next: Cell<u64>,
    /// What is being looked up ([`HostApi::look`]), and where its finds come from.
    looking: RefCell<HashMap<u64, async_channel::Receiver<String>>>,
    /// The folder chooser is open: there is one at a time, whoever asks.
    picking: Cell<bool>,
    pub telemetry: RefCell<Telemetry>,
}

struct Waiting {
    result: async_channel::Sender<String>,
    /// Its `type`.
    command: String,
    /// When it was sent, until the core's first answer.
    sent: Option<Instant>,
}

#[derive(Clone)]
pub(crate) enum Pane {
    View(Entity<ScriptView>),
    /// Why it is not there.
    Failed(SharedString),
}

impl Link {
    pub fn new(api: Rc<dyn HostApi>) -> Rc<Self> {
        Rc::new(Self {
            api,
            shell: RefCell::new(WeakEntity::new_invalid()),
            window: Cell::default(),
            ui: RefCell::default(),
            panes: RefCell::default(),
            placed: RefCell::default(),
            packages: RefCell::default(),
            marks: Marks::default(),
            work: Cell::default(),
            waiting: RefCell::default(),
            next: Cell::new(1),
            looking: RefCell::default(),
            picking: Cell::default(),
            telemetry: RefCell::default(),
        })
    }

    pub fn took(&self, timing: Timing, name: &str, took: Duration) {
        let slow = self.telemetry.borrow_mut().record(timing, name, took, Instant::now());
        if let Some(slow) = slow {
            eprintln!("{slow}");
        }
    }

    /// The core answered: for a command that takes its time, before its result.
    pub fn answered(&self, id: u64) {
        let sent = self.waiting.borrow_mut().get_mut(&id).and_then(|waiting| Some((waiting.command.clone(), waiting.sent.take()?)));
        if let Some((kind, at)) = sent {
            self.took(Timing::Command, &kind, at.elapsed());
        }
    }

    /// Its one end.
    pub fn ended(&self, id: u64, end: &End) {
        if let Some(waiting) = self.waiting.borrow_mut().remove(&id) {
            waiting.result.try_send(end.json(&waiting.command).to_string()).ok();
        }
    }

    /// Has `request` sent, or says at once why it isn't.
    fn asks(self: &Rc<Self>, request: Result<trust::Request, No>) -> Result<impl Future<Output = HostResult> + Send + use<>, HostError> {
        let (sent, end) = match request {
            Ok(request) => (Some(self.send(request)?), None),
            Err(No::Ends(end)) => (None, Some(end.json("").to_string())), // (it has no reply)
            Err(No::Throws(why)) => return Err(HostError::new(why)),
        };
        Ok(async move {
            match sent {
                Some(sent) => sent.await,
                None => Ok(HostValue::Str(end.expect("it is one of the two"))),
            }
        })
    }

    /// Sends `request` once the script is done, and waits for its end.
    fn send(self: &Rc<Self>, request: trust::Request) -> Result<impl Future<Output = HostResult> + Send + use<>, HostError> {
        let id = self.next.replace(self.next.get() + 1);
        let link = self.clone();
        let (command, sent) = (request.name().to_owned(), Some(Instant::now()));
        later(move |cx| link.api.send(id, request, cx))?;
        let (result, receiver) = async_channel::bounded(1);
        self.waiting.borrow_mut().insert(id, Waiting { result, command, sent });
        Ok(async move { receiver.recv().await.map(HostValue::Str).map_err(|_| HostError::new("the window closed")) })
    }

    /// Opens the system's folder chooser once the script is done, and waits for the folder: `null` for none.
    fn pick_folder(self: &Rc<Self>) -> Result<impl Future<Output = HostResult> + Send + use<>, HostError> {
        if self.picking.get() {
            return Err(HostError::new("a folder is being chosen already"));
        }
        let (result, receiver) = async_channel::bounded(1);
        let link = self.clone();
        let chosen = move |chosen: Result<Option<PathBuf>, String>| {
            link.picking.set(false);
            let folder = chosen.and_then(|path| path.map(|path| path.into_os_string().into_string().map_err(|_| "the folder's path is no text".to_string())).transpose());
            result.try_send(folder.map(|path| path.map_or(HostValue::Null, HostValue::Str)).map_err(HostError::new)).ok();
        };
        let api = self.api.clone();
        later(move |cx| api.pick_folder(Box::new(chosen), cx))?;
        self.picking.set(true);
        Ok(async move { receiver.recv().await.unwrap_or_else(|_| Err(HostError::new("the window closed"))) })
    }

    /// The files on the clipboard: a list of their paths, as JSON.
    fn copied_files(&self) -> Result<impl Future<Output = HostResult> + Send + use<>, HostError> {
        let (result, receiver) = async_channel::bounded(1);
        let api = self.api.clone();
        let heard = move |paths: Vec<String>| {
            result.try_send(Value::from(paths).to_string()).ok();
        };
        later(move |cx| api.copied_files(Box::new(heard), cx))?;
        Ok(async move { receiver.recv().await.map(HostValue::Str).map_err(|_| HostError::new("the window closed")) })
    }

    /// Starts `ask` ([`HostApi::look`], [`HostApi::replace`] or [`HostApi::git`]) once the script is done: its number, for [`Self::look_next`].
    fn look(self: &Rc<Self>, request: Value, ask: fn(&dyn HostApi, Value, Finds, &mut App)) -> Result<u64, HostError> {
        let id = self.next.replace(self.next.get() + 1);
        let (found, finds) = async_channel::unbounded();
        let api = self.api.clone();
        later(move |cx| {
            // (it may have been stopped meanwhile)
            if !found.is_closed() {
                ask(&*api, request, found, cx);
            }
        })?;
        let mut looking = self.looking.borrow_mut();
        looking.retain(|_, finds| !(finds.is_closed() && finds.is_empty())); // it was told that it is over
        looking.insert(id, finds);
        Ok(id)
    }

    /// More of what was found; `null` at the end, or when it was stopped.
    fn look_next(self: &Rc<Self>, id: u64) -> impl Future<Output = HostResult> + Send + use<> {
        let finds = self.looking.borrow().get(&id).cloned();
        async move {
            let Some(finds) = finds else { return Ok(HostValue::Null) };
            Ok(finds.recv().await.map_or(HostValue::Null, HostValue::Str))
        }
    }

    fn look_stop(&self, id: u64) {
        if let Some(finds) = self.looking.borrow_mut().remove(&id) {
            finds.close();
            while finds.try_recv().is_ok() {} // what was found and not asked for is for nobody
        }
    }

    fn tell(self: &Rc<Self>, tell: impl FnOnce(&mut Shell, &mut gpui_kit::Context<Shell>) + 'static) {
        gpui_shell::with_current_app(|cx| self.tell_in(cx, tell));
    }

    /// [`Self::tell`], from outside a script.
    pub fn tell_in(self: &Rc<Self>, cx: &mut App, tell: impl FnOnce(&mut Shell, &mut gpui_kit::Context<Shell>) + 'static) {
        let link = self.clone();
        cx.defer(move |cx| {
            let shell = link.shell.borrow().clone();
            shell.update(cx, tell).ok();
        });
    }
}

/// A list of paths, as a script gives it.
fn paths_of(text: &str) -> Result<Vec<String>, HostError> {
    serde_json::from_str(text).map_err(|_| HostError::new("it takes a list of paths"))
}

fn not_while_drawing() -> Result<(), HostError> {
    match gpui_shell::current_phase() {
        Some(phase @ (ScopePhase::Render | ScopePhase::Layout)) => Err(HostError::new(format!("not while drawing (the {} phase): do it in an event handler", phase.as_str()))),
        _ => Ok(()),
    }
}

/// Only what the user just did may ask for `what`.
fn by_hand(what: &str) -> Result<(), HostError> {
    let asked = gpui_shell::in_user_gesture();
    asked.then_some(()).ok_or_else(|| HostError::new(format!("{what} is the user's to ask for: only in the handler of a click, a key or a submit, and before its first `await`")))
}

/// Runs `body` when what runs now is done: a script must not find the window half changed.
fn later(body: impl FnOnce(&mut App) + 'static) -> Result<(), HostError> {
    not_while_drawing()?;
    gpui_shell::with_current_app(|cx| cx.defer(body)).ok_or_else(|| HostError::new("only from a view's `init`, an event handler or a task"))
}

/// One provider's context.
pub(crate) struct Provider {
    pub trust: Trust,
    runtime: Rc<ShellRuntime>,
    policy: Rc<Policy>,
    strikes: Rc<Cell<u32>>,
    link: Rc<Link>,
    /// The views that watched the store and are gone: `deckhand.js` has yet to hear of them.
    gone: Rc<RefCell<Vec<String>>>,
    roots: Roots,
}

/// The view each application is shown by, the panel's own or the pane's. Whatever else fails in the
/// application (a view in that one, its `watch()`) is the root's to say.
type Roots = Rc<RefCell<HashMap<u64, EntityId>>>;

type Views = Rc<RefCell<HashMap<u64, WeakEntity<ScriptView>>>>;

/// What a panel or a mod's pane runs of `files`: not what they have of the window's own `lib/`. That
/// is loaded once in a context, for all of it: another store would never hear of a change.
pub(crate) fn own_sources(files: &Sources, shipped: &Sources) -> Sources {
    files.iter().filter(|(path, _)| !(path.starts_with("lib/") && shipped.contains_key(*path))).map(|(path, source)| (path.clone(), source.clone())).collect()
}

/// How `deckhand.js` names an application of its context, whose every view goes with it.
fn application_name(id: u64) -> String {
    format!("application {id}")
}

/// The application [`application_name`] named.
fn application_named(name: &str) -> Option<u64> {
    name.strip_prefix("application ")?.parse().ok()
}

fn root_of(roots: &Roots, application: Option<u64>) -> Option<EntityId> {
    roots.borrow().get(&application?).copied()
}

fn json_of(value: &HostValue) -> Value {
    match value {
        HostValue::Null => Value::Null,
        HostValue::Bool(on) => (*on).into(),
        // JavaScript has one kind of number; a session's id is written as one, not as `3.0`
        HostValue::Number(n) if n.fract() == 0. && n.abs() < 9e15 => (*n as i64).into(),
        HostValue::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
        HostValue::Str(text) => text.clone().into(),
        HostValue::Array(items) => items.iter().map(json_of).collect(),
        HostValue::Object(fields) => Value::Object(fields.iter().map(|(key, value)| (key.clone(), json_of(value))).collect()),
    }
}

fn prop<'a>(args: &'a ComponentArgs, name: &str) -> &'a str {
    args.props().get(name).and_then(HostValue::as_str).unwrap_or_default()
}

/// `deckhand_host`: what `deckhand.js` is written over. A mod's has no more than its own actions and
/// its own views, so nothing it reaches there can do more.
fn host_module(trust: &Trust, link: &Rc<Link>, gone: &Rc<RefCell<Vec<String>>>, roots: &Roots) -> HostModule {
    let views = Views::default();
    let (mine, left) = (views.clone(), gone.clone());
    let (to, origin, roots) = (link.clone(), trust.origin(), roots.clone());
    let module = HostModule::new(MODULE)
        .function("view", move |_| {
            let view = gpui_shell::current_view().ok_or_else(|| HostError::new("watch() belongs in a view's `init`"))?;
            let id = view.entity_id().as_u64();
            if mine.borrow_mut().insert(id, view.downgrade()).is_none() {
                let (mine, left) = (mine.clone(), left.clone());
                gpui_shell::with_current_app(|cx| {
                    cx.observe_release(&view, move |_, _| {
                        mine.borrow_mut().remove(&id);
                        left.borrow_mut().push(id.to_string());
                    })
                    .detach();
                });
            }
            let application = gpui_shell::current_application().map_or(HostValue::Null, |id| application_name(id).into());
            Ok(HostValue::Array(vec![id.to_string().into(), application]))
        })
        .function("failed", move |args| {
            let application = gpui_shell::current_application().or(application_named(args.string(0)?));
            let (origin, message, roots) = (origin.clone(), args.string(1)?.to_string(), roots.clone());
            to.tell(move |shell, cx| shell.script_failed(origin, root_of(&roots, application), message, cx));
            Ok(HostValue::Null)
        })
        .function("refresh", move |args| {
            let id = args.string(0)?.parse::<u64>().map_err(|_| HostError::new("not a view"))?;
            not_while_drawing()?;
            let view = views.borrow().get(&id).and_then(WeakEntity::upgrade);
            let live = view.is_some_and(|view| gpui_shell::with_current_app(|cx| view.update(cx, |view, cx| view.refresh(cx))).is_some());
            if !live {
                views.borrow_mut().remove(&id);
            }
            Ok(HostValue::from(live))
        });
    let (own, to) = (trust.clone(), link.clone());
    let package = if let Trust::Mod(id) = &own { to.packages.borrow().get(id).copied() } else { None };
    let module = module.async_function("action", move |args| {
        let mod_id = args.get(1).and_then(HostValue::as_str);
        let request = trust::gate(&own, Call::Action { mod_id, package, action_id: args.string(0)? }, gpui_shell::in_user_gesture());
        // (whose it is comes first: what a mod may never do isn't a question of a press)
        if request.is_ok() {
            by_hand("action()")?;
        }
        to.asks(request)
    });
    let (own, to) = (trust.clone(), link.clone());
    let module = module.async_function("command", move |args| {
        let command: Value = serde_json::from_str(args.string(0)?).map_err(|error| HostError::new(error.to_string()))?;
        to.asks(trust::gate(&own, Call::Command(&command), gpui_shell::in_user_gesture()))
    });
    let (own, to) = (trust.clone(), link.clone());
    let module = module.function("run", move |args| {
        let action = trust::gate_run(&own, args.string(0)?).map_err(HostError::new)?;
        if BY_HAND.contains(&action.id) {
            by_hand(action.id)?;
        }
        let (link, origin) = (to.clone(), own.origin());
        later(move |cx| link.api.run_action(action, origin, cx))?;
        Ok(HostValue::Null)
    });
    let own_panels = matches!(trust, Trust::Bundled);
    let (to, does, gits, next, stop) = (link.clone(), link.clone(), link.clone(), link.clone(), link.clone());
    let module = module
        .function("look", move |args| {
            if !own_panels {
                return Err(HostError::new("only Deckhand's own panels look into files"));
            }
            let request = serde_json::from_str(args.string(0)?).map_err(|error| HostError::new(error.to_string()))?;
            Ok(HostValue::Number(to.look(request, |api, request, found, cx| api.look(request, found, cx))? as f64))
        })
        .function("replace", move |args| {
            if !own_panels {
                return Err(HostError::new("only Deckhand's own panels replace in files"));
            }
            by_hand("replace()")?;
            let request = serde_json::from_str(args.string(0)?).map_err(|error| HostError::new(error.to_string()))?;
            Ok(HostValue::Number(does.look(request, |api, request, told, cx| api.replace(request, told, cx))? as f64))
        })
        .function("git", move |args| {
            if !own_panels {
                return Err(HostError::new("only Deckhand's own panels have git do something"));
            }
            // it changes files, and reaches the network
            by_hand("git()")?;
            let request = serde_json::from_str(args.string(0)?).map_err(|error| HostError::new(error.to_string()))?;
            Ok(HostValue::Number(gits.look(request, |api, request, found, cx| api.git(request, found, cx))? as f64))
        })
        .async_function("look_next", move |args| {
            let id = args.number(0)?;
            Ok(next.look_next(if own_panels { id as u64 } else { 0 }))
        })
        .function("look_stop", move |args| {
            if own_panels {
                stop.look_stop(args.number(0)? as u64);
            }
            Ok(HostValue::Null)
        });
    let own_actions = !matches!(trust, Trust::Mod(_));
    let module = module.function("actions", move |_| {
        let row = |a: &ActionSpec| json!({ "id": a.id, "label": a.label, "shortcut": a.default_shortcut });
        Ok(HostValue::Str(ACTIONS.iter().filter(|_| own_actions).map(row).collect::<Value>().to_string()))
    });
    if let Trust::Mod(id) = trust {
        let (id, own, asks) = (id.clone(), id.clone(), id.clone());
        let module = ["copy_files", "copied_files", "file_stamps"].into_iter().fold(module, |module, name| {
            let id = id.clone();
            module.function(name, move |_| Err(HostError::new(format!("the mod {id} may not see or copy files"))))
        });
        return module
            .function("pick_folder", move |_| Err(HostError::new(format!("the mod {asks} may not ask for a folder"))))
            .function("copy_secret", |_| Err(HostError::new("a mod may not write the clipboard")))
            .function("toast", move |_| Err(HostError::new(format!("the mod {id} may not show a message as the window"))))
            .function("perf_snapshot", move |_| Err(HostError::new(format!("the mod {own} may not see how long the window takes"))));
    }

    let (to, from) = (link.clone(), trust.clone());
    let module = module.function("ui", move |args| {
        let partial: Map<String, Value> = serde_json::from_str(args.string(0)?).map_err(|_| HostError::new("setUi() takes an object"))?;
        not_while_drawing()?;
        let from = from.clone();
        to.tell(move |shell, cx| shell.merge_ui(partial, Some(from), cx));
        Ok(HostValue::Null)
    });
    let to = link.clone();
    let module = module.async_function("pick_folder", move |_| {
        // it covers the window, and what is chosen in it is the user's word
        by_hand("pickFolder()")?;
        to.pick_folder()
    });
    let to = link.clone();
    let module = module.function("copy_files", move |args| {
        let (paths, api) = (paths_of(args.string(0)?)?, to.api.clone());
        later(move |cx| api.copy_files(paths, cx))?;
        Ok(HostValue::Null)
    });
    let to = link.clone();
    let module = module.function("copy_secret", move |args| {
        by_hand("copySecret()")?;
        let (text, api) = (args.string(0)?.to_string(), to.api.clone());
        later(move |cx| api.copy_secret(text, cx))?;
        Ok(HostValue::Null)
    });
    let to = link.clone();
    let module = module.async_function("copied_files", move |_| to.copied_files());
    // (a folder may hold a lot: not on the window's own thread)
    let module = module.async_function("file_stamps", move |args| {
        let paths = paths_of(args.string(0)?)?;
        let looked = gpui_shell::with_current_app(|cx| cx.background_spawn(async move { stamps::of(&paths).to_string() }));
        let looked = looked.ok_or_else(|| HostError::new("only from a view's `init`, an event handler or a task"))?;
        Ok(async move { Ok(HostValue::Str(looked.await)) })
    });
    let to = link.clone();
    let module = module.function("perf_snapshot", move |_| Ok(HostValue::Str(to.telemetry.borrow().snapshot().to_string())));
    let to = link.clone();
    let module = module.function("toast", move |args| {
        let tone = components::tone_named(args.string(1)?).ok_or_else(|| HostError::new("there is no such tone"))?;
        let (text, link) = (args.string(0)?.to_string(), to.clone());
        later(move |cx| {
            if let Some(window) = link.window.get() {
                window.update(cx, |_, window, cx| Toast::new(tone, text).show(window, cx)).ok();
            }
        })?;
        Ok(HostValue::Null)
    });
    let (to, origin) = (link.clone(), trust.origin());
    let module = module.component("Surface", move |args, window, cx| {
        let Some(kind) = SurfaceKind::named(prop(&args, "kind")) else {
            return components::problem(format!("There is no surface `{}`", prop(&args, "kind")), "Its kinds are in deckhand.d.ts.");
        };
        let props = json_of(args.props());
        let inspected = inspect::surface(args.id(), prop(&args, "kind"), &props, window, cx);
        inspect::noted(inspected, to.api.mount_surface(SurfaceMount { id: args.id().to_string().into(), kind, origin: origin.clone(), props }, window, cx))
    });
    let to = link.clone();
    module.component("ModSlot", move |args, window, cx| mod_slot(&to, &args, window, cx))
}

/// A mod's pane, marked as the mod's wherever a panel puts it.
fn mod_slot(link: &Rc<Link>, args: &ComponentArgs, window: &mut Window, cx: &mut App) -> AnyElement {
    let (mod_id, pane_id) = (prop(args, "mod").to_string(), prop(args, "pane").to_string());
    let pair = (mod_id, pane_id);
    if link.placed.borrow().as_ref() == Some(&pair) {
        return gpui_kit::Empty.into_any_element();
    }
    let (mod_id, pane_id) = &pair;
    let pane = link.panes.borrow().get(&pair).cloned();
    let child = match pane {
        Some(Pane::View(view)) => view.into_any_element(),
        Some(Pane::Failed(why)) => components::problem(format!("The mod {mod_id} stopped"), why),
        None => {
            let kind = SurfaceKind::ModSlot { mod_id: mod_id.clone(), pane_id: pane_id.clone() };
            link.api.mount_surface(SurfaceMount { id: args.id().to_string().into(), kind, origin: Origin::Mod(mod_id.clone()), props: json_of(args.props()) }, window, cx)
        }
    };
    marked_pane(link, &pair, child)
}

pub(crate) fn marked_pane(link: &Rc<Link>, (id, pane): &(String, String), child: AnyElement) -> AnyElement {
    let key = SharedString::from(format!("mod:{id}:{pane}"));
    Marked { link: link.clone(), key, origin: Origin::Mod(id.clone()), child }.into_any_element()
}

impl Provider {
    /// `lib` is the window's own `lib/`, whatever the trust.
    pub fn new(trust: Trust, lib: &Sources, link: &Rc<Link>) -> anyhow::Result<Self> {
        let is_mod = trust.is_mod();
        let mut shared: Sources = lib.iter().filter(|(path, _)| path.starts_with("lib/") && path.ends_with(".js")).map(|(path, source)| (path.clone(), source.clone())).collect();
        shared.insert("deckhand".into(), if is_mod { DECKHAND_JS.into() } else { [DECKHAND_JS, SURFACES_JS].concat() });

        let (strikes, gone, roots) = (Rc::new(Cell::new(0)), Rc::default(), Roots::default());
        let (count, to, origin, own) = (strikes.clone(), link.clone(), trust.origin(), roots.clone());
        let on_error = move |error: ScriptError| {
            if error.stopped {
                count.set(count.get() + 1);
            }
            let (origin, own) = (origin.clone(), own.clone());
            // of one that is not shown (its top level, its first draw) the one that loads it has the error
            to.tell(move |shell, cx| shell.script_failed(origin, root_of(&own, error.application), error.message, cx));
        };
        let options = EmbedOptions {
            components: components::registry(is_mod),
            shared,
            memory_limit: Some(if is_mod { MOD_HEAP } else { PANEL_HEAP }),
            budgets: Some(budgets(&trust)),
            restricted: is_mod,
            on_error: Some(Rc::new(on_error)),
        };
        let name = match &trust {
            Trust::Bundled => "deckhand".to_string(),
            Trust::User => "deckhand.user".into(),
            Trust::Mod(id) => format!("deckhand.mod.{id}"),
        };
        let capabilities = Capabilities::new().clipboard_read(!is_mod).clipboard_write(!is_mod);
        let policy = Policy::new().with_application(name).with_capabilities(capabilities).with_host_module(host_module(&trust, link, &gone, &roots))?;
        let this = Self { trust, runtime: ShellRuntime::new_embedded(&options)?, policy: Rc::new(policy), strikes, link: link.clone(), gone, roots };
        this.runtime.load_shared("deckhand", &this.policy).context("the window's own lib/ does not load")?;
        Ok(this)
    }

    pub fn runtime(&self) -> &Rc<ShellRuntime> {
        &self.runtime
    }

    /// Whether it was stopped too often to be run again.
    pub fn is_out(&self) -> bool {
        self.trust.is_mod() && self.strikes.get() >= STRIKES
    }

    /// Loads `entry` of `sources` without a window: whether it compiles, and has a view.
    pub fn load(&self, sources: &Rc<Sources>, entry: &str) -> anyhow::Result<gpui_shell::LoadedApplication> {
        self.runtime.load_memory_application(sources.clone(), entry, &self.policy)
    }

    /// Loads, mounts and draws `entry` once. On an error nothing of it stays.
    pub fn mount(&self, sources: &Rc<Sources>, entry: &str, props: &Value, window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<ScriptView>> {
        let application = self.load(sources, entry)?;
        let view = self.runtime.mount_application_with(&application, self.policy.clone(), &props.to_string(), window, cx);
        let drawn = view.and_then(|view| ShellRuntime::trial_render(&view, window, cx).map(|()| view).map_err(anyhow::Error::msg));
        match (&drawn, application.id()) {
            (Ok(view), Some(id)) => drop(self.roots.borrow_mut().insert(id, view.entity_id())),
            (Ok(_), None) => {}
            (Err(_), id) => self.forget(id, window, cx),
        }
        drawn
    }

    /// `view` is shown no more: nothing of it hears of a change again, though it is not dropped yet.
    pub fn retire(&self, view: &Entity<ScriptView>, window: &mut Window, cx: &mut App) {
        let application = view.read(cx).application_of(&self.runtime);
        self.forget(application, window, cx);
    }

    fn forget(&self, application: Option<u64>, window: &mut Window, cx: &mut App) {
        application.map(|id| self.roots.borrow_mut().remove(&id));
        self.gone.borrow_mut().extend(application.map(application_name));
        self.tell_gone(window, cx);
    }

    fn tell_gone(&self, window: &mut Window, cx: &mut App) {
        let gone = std::mem::take(&mut *self.gone.borrow_mut());
        if !gone.is_empty() {
            self.hook("gone", &Value::from(gone).to_string(), window, cx).ok();
        }
    }

    fn hook(&self, function: &str, argument: &str, window: &mut Window, cx: &mut App) -> Result<Option<String>, ScriptError> {
        self.runtime.call_host_hook(function, argument, None, self.policy.clone(), window, cx)
    }

    /// Calls one of `__deckhand`'s functions. A `watch()` that is stopped in it is out and its view is
    /// told so, and the others hear of the change all the same.
    pub fn call(&self, function: &str, argument: &str, window: &mut Window, cx: &mut App) {
        self.tell_gone(window, cx);
        let mut failed = self.hook(function, argument, window, cx).err();
        while let Some(error) = failed {
            let taken = self.hook("stopped", "", window, cx).ok().flatten();
            let application = taken.as_deref().and_then(application_named);
            if error.stopped {
                self.strikes.set(self.strikes.get() + 1);
            }
            let (origin, roots) = (self.trust.origin(), self.roots.clone());
            self.link.tell_in(cx, move |shell, cx| shell.script_failed(origin, root_of(&roots, application), error.message, cx));
            // without one to take out, what failed would only fail again
            failed = if taken.is_some() && !self.is_out() { self.hook("again", "", window, cx).err() } else { None };
        }
    }

    #[cfg(test)]
    pub fn strikes(&self) -> u32 {
        self.strikes.get()
    }

    /// What its scripts, and making elements of what they describe, have taken so far.
    #[cfg(test)]
    pub fn script_time(&self) -> Duration {
        let spent = self.runtime.read_metrics();
        spent.script_render_time() + spent.materialize_time()
    }
}
