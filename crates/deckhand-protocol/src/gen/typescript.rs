//! TypeScript: every message for the web client and the integrations, and for plugins the part they see.

use std::{any::TypeId, collections::BTreeMap, fmt::Write as _};

use ts_rs::{Config, TS, TypeVisitor};

use crate::{
    authority::{self, Asker, Is},
    command::{CommandArgs, CommandName, EachCommand, Wire, automation::PluginAdds, desk::UiLookSet, each_command},
    frame::HEADER_BYTES,
    hello::FirstWords,
    limits,
    message::{ClientMessage, CoreMessage, Event},
    plugin::{LocalApproved, PluginCall, PluginCapability, PluginManifest, PluginShown, RemoteUiApproved, StoredValue},
    settings::SettingName,
    version::PROTOCOL,
    view::{EachView, ViewName, each_view},
};

/// The one rule that both sides work out for themselves: `command::files::unsaved`.
const UNSAVED: &str = "/** Whether a document has text that is only in Deckhand: its file has another one, or none of its revisions. */\nexport const unsaved = (doc: { rev: Count, saved?: Count }): boolean => doc.saved !== doc.rev;\n";

const MADE: &str = "// Made by deckhand-gen from crates/deckhand-protocol. Don't edit:\n// cargo run -p deckhand-protocol --features export --bin deckhand-gen\n\n";

/// The types that were asked for, and all they are made of, by name.
struct Types {
    config: Config,
    seen: Vec<TypeId>,
    /// Name to declaration and what it says of itself.
    found: BTreeMap<String, (String, Option<String>)>,
}

impl Types {
    fn new() -> Self {
        Self { config: Config::new(), seen: vec![], found: BTreeMap::new() }
    }
    fn name<T: TS + 'static>(&mut self) -> String {
        self.visit::<T>();
        T::name(&self.config)
    }
    /// # Panics
    /// If two types have one name: TypeScript has a single room for all of them.
    fn write(&self, indent: &str) -> String {
        let mut out = String::new();
        for (declaration, about) in self.found.values() {
            let text = format!("{}export {declaration}\n", about.as_deref().unwrap_or_default());
            text.lines().for_each(|line| writeln!(out, "{}", format!("{indent}{line}").trim_end()).unwrap());
        }
        out
    }
}

impl TypeVisitor for Types {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        if self.seen.contains(&TypeId::of::<T>()) {
            return;
        }
        self.seen.push(TypeId::of::<T>());
        if T::output_path().is_some() {
            let declaration = (T::decl(&self.config), T::docs());
            let before = self.found.insert(T::ident(&self.config), declaration.clone());
            assert!(before.is_none_or(|before| before == declaration), "two types are called {}", T::ident(&self.config));
        }
        T::visit_dependencies(self);
        T::visit_generics(self);
    }
}

struct Replies<'t> {
    types: &'t mut Types,
    out: String,
}
impl EachCommand for Replies<'_> {
    fn visit<C: CommandArgs>(&mut self) {
        let (arguments, reply) = (self.types.name::<C>(), self.types.name::<C::Reply>());
        writeln!(self.out, "  /** {} */\n  \"{}\": {{ arguments: {arguments}; reply: {reply} }};", C::NAME.about(), C::NAME).unwrap();
    }
}

pub fn protocol() -> String {
    let mut types = Types::new();
    types.visit::<FirstWords>();
    types.visit::<ClientMessage>();
    types.visit::<CoreMessage>();
    types.visit::<PluginManifest>();
    let mut replies = Replies { types: &mut types, out: String::new() };
    each_command(&mut replies);
    let replies = replies.out;
    let numbers = [
        ("HEADER_BYTES", HEADER_BYTES as u64),
        ("FRAME_BYTES_MAX", limits::FRAME_BYTES_MAX.into()),
        ("HELLO_BYTES_MAX", limits::HELLO_BYTES_MAX.into()),
        ("CLIENT_BYTES_MAX", limits::CLIENT_BYTES_MAX.into()),
        ("CHUNK_BYTES_MAX", limits::CHUNK_BYTES_MAX.into()),
        ("VIEWS_BYTES_MAX", limits::VIEWS_BYTES_MAX),
        ("DOC_BYTES_MAX", limits::DOC_BYTES_MAX),
        ("IMAGE_BYTES_MAX", limits::IMAGE_BYTES_MAX),
        ("COLUMNS_MAX", limits::COLUMNS_MAX.into()),
        ("ROWS_MAX", limits::ROWS_MAX.into()),
        ("DOC_EDIT_BYTES_MAX", limits::DOC_EDIT_BYTES_MAX as u64),
        ("DOC_OPS_MAX", limits::DOC_OPS_MAX as u64),
    ];
    let numbers: String = numbers.iter().map(|(name, value)| format!("export const {name} = {value};\n")).collect();
    format!(
        "{MADE}export const PROTOCOL = {{ speaks: {}, accepts: {} }} as const;\n{numbers}\n{UNSAVED}\n/** Every command, with what it takes and what it answers. */\nexport interface Commands {{\n{replies}}}\n\n{}",
        PROTOCOL.speaks,
        PROTOCOL.accepts,
        types.write("")
    )
}

struct PluginViews<'t> {
    types: &'t mut Types,
    out: String,
}
impl EachView for PluginViews<'_> {
    fn visit<T: Wire>(&mut self, view: ViewName) {
        if view.is_for_plugins() {
            writeln!(self.out, "    /** {} */\n    readonly {view}?: {};", view.about(), self.types.name::<T>()).unwrap();
        }
    }
}

/// What a plugin sees: the views, events, its actions, its store, the capabilities and its `plugin.toml`.
pub fn plugin_sdk() -> String {
    let mut types = Types::new();
    types.visit::<Event>();
    types.visit::<PluginCall>();
    types.visit::<PluginManifest>();
    types.visit::<PluginShown>();
    // Shapes for documenting contributions and pinned selections, not a command grant.
    types.visit::<PluginAdds>();
    types.visit::<UiLookSet>();
    types.visit::<StoredValue>();
    types.visit::<LocalApproved>();
    types.visit::<RemoteUiApproved>();
    let mut views = PluginViews { types: &mut types, out: String::new() };
    each_view(&mut views);
    let views = views.out;
    format!(
        "{MADE}declare module \"deckhand\" {{\n{PANEL}\n  /** Protocol view types for reference. A pane gets only its own store, even with `read_state`. */\n  export interface PluginViews {{\n{views}  }}\n\n{}}}\n",
        types.write("  ")
    )
}

// Both ordinary and replacement panes receive the same projection (deckhand-shell/src/views.rs).
const PANEL: &str = r#"  export type DeckhandState = {
    readonly views: {
      readonly plugins?: Readonly<Partial<Record<PluginId, { readonly data: Readonly<Record<string, StoredValue>> }>>>;
    };
  };
  export const store: import("../../window/defaults/lib/store.js").Store<DeckhandState>;
  export function watch<T>(selector: (state: DeckhandState) => T, equality?: (a: T, b: T) => boolean): { readonly value: T };
  /** One of this plugin's actions, in a click, key or submit handler before the first await. */
  export function action(id: string): Promise<import("../../window/defaults/lib/store.js").Ended<"plugin.action">>;
"#;

/// The worker is not a panel. Only the host itself may report how its worker ran.
pub fn plugin_worker() -> String {
    let mut out = format!("{MADE}type WorkerCommand =");
    for &name in CommandName::ALL {
        if name != CommandName::PluginReport && authority::offers(Asker::Plugin(PluginCapability::ALL), name) {
            write!(out, "\n  | \"{name}\"").unwrap();
        }
    }
    out.push_str(";\n\ntype WorkerSetting =");
    for &name in SettingName::ALL {
        if matches!(Is::setting(name), Is::Setting { guarded: false, window: false }) {
            write!(out, "\n  | \"{name}\"").unwrap();
        }
    }
    out.push_str(WORKER);
    out
}

// The JavaScript conveniences in deckhand-plugin-host/src/sandbox/prelude.js over the protocol's commands.
const WORKER: &str = r#";

import type { Commands, Event, ExecStatusReply, Happened, PluginExec, PluginPrompt, StoreReply } from "./protocol.gen.js";

type Args<K extends WorkerCommand> = Commands[K]["arguments"] & (
  K extends "setting.set" ? { setting: { name: WorkerSetting } } :
  K extends "agent.restart" ? { which: { kind: "changed" | "all" } } : unknown
);
type Answer<K extends WorkerCommand> = Promise<Commands[K]["reply"]>;
type Prompt = Pick<PluginPrompt, "timeout_ms" | "placeholder"> & { prompt: string };
type Options = Pick<PluginExec, "stdin" | "env"> & { cwd?: PluginExec["folder"]; timeout_s?: number };
type Finished = ExecStatusReply & { state: "done"; code: number | undefined };
type Execution = Promise<Finished> & {
  readonly started: Promise<ExecStatusReply["exec"]>;
};

/** Milliseconds since the Unix epoch. The host flattens the event; a missed batch is just {}. */
declare const milliseconds: unique symbol;
type At = Event["at"] & { readonly [milliseconds]: true };
type Name = Happened["event"] | "missed";
type Prefix<S extends string> = S extends `${infer First}${infer Rest}` ? "*" | `${First}${Prefix<Rest>}` : "*";
type Matches<M> = M extends `${infer Start}*` ? `${Start}${string}` : M;
type Flat<E> = E extends { event: "plugin.exec_done" } ? E & { status: Finished; at: At } : E & { at: At };
type Heard<M> = Flat<Extract<Happened, { event: Matches<M> }>> | ("missed" extends Matches<M> ? { event?: never } : never);
type Handler<M> = (event: Heard<M>) => void;

interface Deck {
  /** Subject to the approved capabilities. Refusals reject with an Error carrying a code. */
  call<K extends WorkerCommand>(command: { type: K } & Args<K>): Answer<K>;
  /** For the next page use deck.call({ type: "state.get", select, after }). */
  state(select?: Args<"state.get">["select"]): Answer<"state.get">;
  log(...values: unknown[]): void;
  toast(message: unknown): Answer<"notice.post">;
  readonly ui: {
    input(options: string | Prompt): Promise<string | null>;
    pick(options: Prompt & { items: readonly string[] }): Promise<string | null>;
    confirm(options: string | Prompt): Promise<true | null>;
  };
  on<M extends Name | Prefix<Name>>(event: M, handler: Handler<M>): void;
  action(name: string, handler: Handler<"plugin.action">): void;
  action(spec: { id: string; title: string; subtitle?: string; handler: Handler<"plugin.action"> }): void;
  exec(command: string, args: readonly string[], options?: Options): Execution;
  exec(shell: string, options?: Options): Execution;
  readonly store: {
    get(...keys: string[]): Promise<StoreReply["values"]>;
    /** null removes a key. */
    set(values: NonNullable<Args<"plugin.store">["set"]>): Promise<StoreReply["values"]>;
  };
  readonly bar: {
    set(bar: Args<"plugin.bar_set">["bar"]): Answer<"plugin.bar_set">;
    remove(bar: string, on: Args<"plugin.bar_remove">["on"]): Answer<"plugin.bar_remove">;
  };
  readonly style: {
    set(style: Args<"plugin.style_set">["style"]): Answer<"plugin.style_set">;
    clear(which: Args<"plugin.style_clear">["which"]): Answer<"plugin.style_clear">;
  };
}

declare global {
  const deck: Readonly<Deck>;
  const console: Record<"log" | "info" | "warn" | "error" | "debug", Deck["log"]>;
}
"#;
