//! DECKHAND: what a host that runs several trust levels needs of a runtime, in one place: its own
//! limits, modules from memory, a restricted global surface, and calls into and errors out of a
//! script. Nothing here exists upstream; the other files only call it.

use std::{
    collections::BTreeMap,
    rc::{Rc, Weak},
    time::Duration,
};

use super::*;

/// How long one entry into a script may run: a render or a list item, an event handler or a resumed
/// task, a module's top level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptBudgets {
    pub render: Duration,
    pub event: Duration,
    pub load: Duration,
}

/// One failed entry into a script.
#[derive(Clone, Debug)]
pub struct ScriptError {
    /// What was thrown, then its stack.
    pub message: String,
    /// `None`: a module's top level, or a call outside a window.
    pub phase: Option<ScopePhase>,
    pub view: Option<gpui::EntityId>,
    /// [`LoadedApplication::id`] of the application it is from: that of the view, or the one it is in.
    pub application: Option<u64>,
    /// It ran out of its budget and was stopped.
    pub stopped: bool,
}

pub(super) type ErrorHook = Rc<dyn Fn(ScriptError)>;

#[derive(Clone, Default)]
pub struct EmbedOptions {
    pub components: FrozenComponentRegistry,
    /// Modules every application of this runtime shares, evaluated once: a bare specifier
    /// (`deckhand`) or a path from the root (`lib/store.js`) to its source.
    pub shared: BTreeMap<String, String>,
    /// Bytes of script heap, everything the runtime itself keeps there included.
    pub memory_limit: Option<usize>,
    pub budgets: Option<ScriptBudgets>,
    /// Withhold every native that reaches past the script's own elements, and the Standard Runtime.
    pub restricted: bool,
    /// Called while the script's entry unwinds: it must not call back into the runtime.
    pub on_error: Option<Rc<dyn Fn(ScriptError)>>,
}

/// The runtime's limits and module chain, instead of the upstream ones: no module is read from disk.
pub(super) fn configure(runtime: &JitRuntime, options: &EmbedOptions, components: RegisteredComponentModule, app_modules: &AppModules) {
    if let Some(limit) = options.memory_limit {
        runtime.set_memory_limit(limit);
    }
    if let Some(ScriptBudgets { render, event, load }) = options.budgets {
        runtime.set_interrupt_handler(Some(Box::new(sandbox::deadline(sandbox::Budgets { render, event, detached: load }))));
    }
    let memory = MemoryModules { shared: Rc::new(options.shared.clone()), apps: app_modules.clone() };
    if options.restricted {
        runtime.set_loader(
            (components.clone(), builtin_resolver(), host_modules::HostModuleLoader, memory.clone()),
            (components, builtin_loader(), host_modules::HostModuleLoader, memory),
        );
    } else {
        runtime.set_loader(
            (components.clone(), standard::resolver(), builtin_resolver(), host_modules::HostModuleLoader, memory.clone()),
            (components, standard::loader(), builtin_loader(), host_modules::HostModuleLoader, memory),
        );
    }
}

const SCHEME: &str = "mem:";

/// Resolves and loads the shared modules and the files of applications held in memory.
#[derive(Clone)]
struct MemoryModules {
    shared: Rc<BTreeMap<String, String>>,
    apps: AppModules,
}

impl MemoryModules {
    fn sources(&self, name: &str) -> Option<Rc<BTreeMap<String, String>>> {
        let generation = AppModules::generation(name)?;
        self.apps.applications.borrow().iter().find(|app| app.generation == generation)?.sources.clone()
    }

    fn find(&self, base: &str, name: &str) -> Option<String> {
        if !name.starts_with("./") && !name.starts_with("../") {
            return self.shared.contains_key(name).then(|| format!("{SCHEME}{name}"));
        }
        let from = AppModules::untag(base).strip_prefix(SCHEME)?;
        let mut path: Vec<&str> = from.split('/').collect();
        path.pop();
        for part in name.split('/') {
            match part {
                "." | "" => {}
                ".." => {
                    path.pop()?; // above the root
                }
                part => path.push(part),
            }
        }
        let path = path.join("/");
        for path in [path.clone(), format!("{path}.js")] {
            if let Some(sources) = self.sources(base)
                && sources.contains_key(&path)
            {
                return Some(format!("{SCHEME}{path}?v={}", AppModules::generation(base)?));
            }
            if self.shared.contains_key(&path) {
                return Some(format!("{SCHEME}{path}"));
            }
        }
        None
    }
}

impl Resolver for MemoryModules {
    fn resolve<'js>(&mut self, ctx: &Ctx<'js>, base: &str, name: &str, _attributes: Option<ImportAttributes<'js>>) -> JsResult<String> {
        self.find(base, name).ok_or_else(|| {
            let base = AppModules::untag(base).trim_start_matches(SCHEME);
            js_error::error(ctx, &format!("cannot resolve module `{name}` from `{base}`"))
        })
    }
}

impl Loader for MemoryModules {
    fn load<'js>(&mut self, ctx: &Ctx<'js>, name: &str, _attributes: Option<ImportAttributes<'js>>) -> JsResult<Module<'js, Declared>> {
        let path = AppModules::untag(name).trim_start_matches(SCHEME);
        let source = match self.sources(name) {
            Some(sources) => sources.get(path).cloned(),
            None => self.shared.get(path).cloned(),
        };
        let source = source.ok_or_else(|| js_error::error(ctx, &format!("module `{path}` is gone")))?;
        Module::declare(ctx.clone(), name, source)
    }
}

/// Makes `policy` the one outside any call while it lives: a module's top level runs in none.
struct AsDefaultPolicy(Rc<Policy>);

impl AsDefaultPolicy {
    fn set(policy: &Rc<Policy>) -> Self {
        let before = crate::policy::default();
        crate::policy::set_default(policy.duplicate());
        Self(before)
    }
}

impl Drop for AsDefaultPolicy {
    fn drop(&mut self) {
        crate::policy::set_default(self.0.duplicate());
    }
}

impl LoadedApplication {
    /// Which of its runtime's applications it is: [`crate::current_application`] while its script runs.
    pub fn id(&self) -> Option<u64> {
        self.view_type.application.as_ref().map(|application| application.id())
    }
}

impl ScriptView {
    /// [`LoadedApplication::id`] of the application it is from, if that is one of `runtime`'s.
    pub fn application_of(&self, runtime: &Rc<ShellRuntime>) -> Option<u64> {
        if !Rc::ptr_eq(&self.runtime(), runtime) {
            return None;
        }
        self.application_generation().map(|application| application.id())
    }
}

impl ShellRuntime {
    /// An isolated runtime under the host's `options`.
    pub fn new_embedded(options: &EmbedOptions) -> Result<Rc<Self>> {
        // DECKHAND: UI panels and mods run on the plain QuickJS interpreter without the JIT's
        // feedback/snapshot/compile backend, which otherwise stalls first renders by 200-500ms
        // and slows polymorphic UI builders 3x even when warm.
        let runtime = JitRuntime::builder().build_interpreter().map_err(|error| anyhow!("failed to start the JavaScript runtime: {error}"))?;
        Self::new_isolated_with_components_dependency_store_and_runtime(options.components.clone(), GitDependencyStore::new(std::path::PathBuf::new()), runtime, Some(options))
    }

    /// Evaluates a shared module, for what it does when it is loaded.
    pub fn load_shared(&self, specifier: &str, policy: &Rc<Policy>) -> Result<()> {
        let _policy = AsDefaultPolicy::set(policy);
        let source = format!("import {specifier:?};");
        self.with_jit_suspended(|| self.with_js(|ctx| Module::evaluate(ctx.clone(), "mem:boot", source)?.finish::<()>()))
    }

    /// Loads an application from `sources` (path from the root -> source): its entry's default export
    /// must be a view class. Needs no window.
    pub fn load_memory_application(self: &Rc<Self>, sources: Rc<BTreeMap<String, String>>, entry: &str, policy: &Rc<Policy>) -> Result<LoadedApplication> {
        let source = sources.get(entry).ok_or_else(|| anyhow!("there is no `{entry}`"))?.clone();
        let lease = self.app_modules.register_with_sources(SCHEME.into(), BTreeMap::new(), Some(sources));
        let application = ApplicationGeneration::new(self.next_application_generation.get());
        self.next_application_generation.set(self.next_application_generation.get() + 1);

        let _policy = AsDefaultPolicy::set(policy);
        let _application = scope::enter_application(application.clone());
        let name = format!("{SCHEME}{entry}?v={}", lease.generation());
        let loaded = self.load_source_with_lease(&name, &source, Some(lease), Some(application.clone()));
        if loaded.is_err() {
            self.release_application_generation_without_context(&application);
        }
        Ok(LoadedApplication { runtime: Rc::downgrade(self), view_type: loaded?, mounted: Cell::new(false) })
    }

    /// [`Self::mount_application`] under a policy, with `init`'s props as JSON.
    pub fn mount_application_with(self: &Rc<Self>, application: &LoadedApplication, policy: Rc<Policy>, props: &str, window: &mut Window, cx: &mut App) -> Result<Entity<ScriptView>> {
        anyhow::ensure!(Weak::ptr_eq(&application.runtime, &Rc::downgrade(self)), "loaded application belongs to a different ShellRuntime");
        anyhow::ensure!(!application.mounted.replace(true), "loaded application has already been mounted");
        let props = self.with_js(|ctx| Ok(Persistent::save(ctx, ctx.json_parse(props)?)))?;
        self.instantiate_view_with_props(&application.view_type, policy, Some(props), window, cx)
    }

    /// Runs `view`'s script now, before anything shows it: what it threw, if it did.
    pub fn trial_render(view: &Entity<ScriptView>, window: &mut Window, cx: &mut App) -> std::result::Result<(), String> {
        view.update(cx, |view, cx| {
            view.rebuild(window, cx);
            view.build_error().map_or(Ok(()), |error| Err(error.to_owned()))
        })
    }

    /// Calls `globalThis.__deckhand[function](argument)`, as `view`'s script when it names one, then
    /// runs the promise jobs it queued. The string it returned, if it did. Whose an error is,
    /// the hook's own script knows: it is returned and not reported.
    pub fn call_host_hook(self: &Rc<Self>, function: &str, argument: &str, view: Option<Entity<ScriptView>>, policy: Rc<Policy>, window: &mut Window, cx: &mut App) -> std::result::Result<Option<String>, ScriptError> {
        let (_scope, _) = scope::enter_with_runtime(self, window, cx, ScopePhase::Event, view, policy);
        let result = self.with_js_unreported(|ctx| {
            let hooks: Object = ctx.globals().get("__deckhand")?;
            let hook: Function = hooks.get(function)?;
            let value: Value = hook.call((argument,))?;
            value.as_string().map(|text| text.to_string()).transpose()
        });
        let result = result.map_err(|error| ScriptError { message: format!("{error:#}"), phase: scope::current_phase(), view: None, application: None, stopped: sandbox::take_stopped() });
        scheduler::drain_runtime_jobs(self, window, cx);
        result
    }

    pub(super) fn report_script_error(&self, message: &str) {
        let stopped = sandbox::take_stopped();
        if let Some(on_error) = &self.on_error {
            on_error(ScriptError {
                message: message.to_owned(),
                phase: scope::current_phase(),
                view: scope::current_view().map(|view| view.entity_id()),
                application: scope::current_application(),
                stopped,
            });
        }
    }
}

/// Leaves a restricted runtime's scripts the language, their own elements and inputs, and timers. An
/// allowlist: a native a later upstream version adds is withheld until it is named here.
pub(super) fn lock_down(ctx: &Ctx<'_>) -> JsResult<()> {
    ctx.eval::<(), _>(LOCK_DOWN)
}

const LOCK_DOWN: &str = r##"
(() => {
  "use strict";
  const { defineProperty, getOwnPropertyNames, freeze } = Object;
  const LANGUAGE = new Set(`globalThis Infinity NaN undefined Object Function Error EvalError RangeError ReferenceError SyntaxError
    TypeError URIError InternalError AggregateError Iterator Array parseInt parseFloat isNaN isFinite String Number Boolean Symbol
    Math Reflect JSON Date RegExp Proxy Map Set WeakMap WeakSet WeakRef FinalizationRegistry ArrayBuffer Int8Array Uint8Array
    Uint8ClampedArray Int16Array Uint16Array Int32Array Uint32Array Float16Array Float32Array Float64Array BigInt BigInt64Array
    BigUint64Array DataView Promise queueMicrotask escape unescape encodeURI encodeURIComponent decodeURI decodeURIComponent
    structuredClone console TextEncoder TextDecoder setTimeout setInterval clearTimeout clearInterval require`.split(/\s+/));
  const OWN = new Set(`gpui gpui_components nullaryStyles nullaryStyleIndexes paramStyles behaviorNames anchorNames diagnostics
    construct initialize checkpoint_view async_cx unknown attach applyNullaryStyle applyParamStyle apply state group_hover
    template template_begin template_end template_abort template_instantiate text_slot
    theme_dirty theme_revision theme_snapshot prepare_theme
    host_call host_async_call without_gesture component spawn sleep timer_after timer_every
    view_new view_set_props view_release child_view
    div h_flex v_flex text svg image path background button link checkbox switch tabs tab progress progress_track
    progress_indicator accordion accordion_item accordion_header accordion_panel accordion_trigger pagination pagination_items
    avatar avatar_image avatar_fallback radio toggle radio_group toggle_group collapsible scrollbar
    table table_header table_body table_caption table_row table_head table_cell h_resizable v_resizable resizable_panel
    v_virtual_list h_virtual_list list uniform_list virtual_scroll_new virtual_scroll_to_item virtual_scroll_to_bottom
    virtual_scroll_offset virtual_scroll_content_size virtual_scroll_viewport_size virtual_scroll_release
    focus_handle_new focus_is_focused focus_release
    input_state_new input_value input_set_value input_set_step input_set_min input_set_max input_set_masked input_set_loading
    input_on input_release input_element number_input_element input_token_call
    textarea_state_new textarea_value textarea_set_value textarea_on textarea_set_rows textarea_set_auto_grow
    textarea_set_soft_wrap textarea_set_submit_on_enter textarea_release textarea_element textarea_token_call
    slider_state_new slider_value slider_set_value slider_bounds slider_on slider_release slider_element slider_track_element
    slider_indicator_element slider_thumb_element
    window_rem_size window_line_height window_viewport_size window_appearance window_is_active`.split(/\s+/).map((n) => "__" + n));
  // DECKHAND: not on an element either: they reach past it (the whole window's mouse, a press anywhere
  // outside, the title bar, the paths of files, URLs; a tooltip is drawn over the window, in no place's bounds).
  const BEHAVIORS = new Set(["href", "drag_paths", "on_drop", "on_window_mouse_move", "on_window_mouse_up", "on_mouse_down_out", "window_control_area", "tooltip"]);

  const refuse = (what) => {
    throw new TypeError(`${what} is not available to a mod`);
  };
  const has = Set.prototype.has.call.bind(Set.prototype.has);
  const includes = String.prototype.includes.call.bind(String.prototype.includes);
  const fixed = (object, name, value) => defineProperty(object, name, { value, writable: false, enumerable: true, configurable: false });

  // A path names a bundled asset. With a scheme it would be a request, and its URL a message.
  for (const name of ["__image", "__svg", "__avatar_image"]) {
    const native = globalThis[name];
    fixed(globalThis, name, (path) => (includes(path, ":") ? refuse("an image from a URL") : native(path)));
  }
  const apply = globalThis.__apply;
  fixed(globalThis, "__apply", (id, name, args) => (has(BEHAVIORS, name) ? refuse("." + name + "()") : apply(id, name, args)));

  const gpui = globalThis.__gpui;
  for (const name of ["set_theme", "fps_monitor", "show_fps_monitor", "hide_fps_monitor", "fps_monitor_visible", "dock_area", "dock_content"]) {
    gpui[name] = () => refuse(name);
  }
  for (const name of ["DockArea", "Popover", "HoverCard", "Popup", "Select", "Combobox", "DatePicker", "CalendarState", "OtpState", "OtpInput", "TextView"]) {
    gpui[name] = freeze({ new: () => refuse(name), html: () => refuse(name), markdown: () => refuse(name) });
  }
  const { rem_size, line_height, viewport_size, appearance, is_window_active } = globalThis.window;
  globalThis.window = freeze({ rem_size, line_height, viewport_size, appearance, is_window_active });

  for (const name of getOwnPropertyNames(globalThis)) {
    if (name === "window" || has(LANGUAGE, name) || has(OWN, name)) continue;
    if (name.startsWith("__")) fixed(globalThis, name, () => refuse(name.slice(2)));
    else if (!delete globalThis[name]) refuse(name);
  }
})();
"##;
