//! TypeScript: every message for the web client and the integrations, and for plugins the part they see.

use std::{any::TypeId, collections::BTreeMap, fmt::Write as _};

use ts_rs::{Config, TS, TypeVisitor};

use crate::{
    command::{CommandArgs, EachCommand, Wire, each_command},
    frame::HEADER_BYTES,
    hello::FirstWords,
    limits,
    message::{ClientMessage, CoreMessage, Event},
    plugin::{LocalApproved, PluginCall, PluginManifest, PluginShown, RemoteUiApproved, StoredValue},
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
    types.visit::<StoredValue>();
    types.visit::<LocalApproved>();
    types.visit::<RemoteUiApproved>();
    let mut views = PluginViews { types: &mut types, out: String::new() };
    each_view(&mut views);
    let views = views.out;
    format!(
        "{MADE}declare module \"deckhand\" {{\n  /** What the desk shows, for a plugin with the capability `read_state`. */\n  export interface PluginViews {{\n{views}  }}\n\n{}}}\n",
        types.write("  ")
    )
}
