//! Ids. Each kind is a type of its own, and its text says the kind: `tab_12`. What lives on another machine
//! names it: `tab_12@3f9a0c11d2e4b5a6`. A text instead of a number, so it can be a key in JavaScript, and so
//! that an agent which passes a session where a tab belongs is told so.

use std::{fmt, hash::Hash, marker::PhantomData, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use crate::{
    limits::ID_BYTES_MAX,
    number::{DIGITS_MAX, digits},
};

/// A machine: chosen at random when Deckhand first runs there, and exchanged when two are paired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MachineId(pub [u8; 8]);

impl fmt::Display for MachineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl FromStr for MachineId {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        hex(text).map(Self).ok_or_else(|| BadId(format!("a machine is 16 digits 0-9 a-f, not {}", quoted(text))))
    }
}

/// `N` bytes from exactly `2 * N` lower-case digits.
pub(crate) fn hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.as_bytes();
    if digits.len() != 2 * N || !digits.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut bytes = [0; N];
    for (byte, pair) in bytes.iter_mut().zip(digits.chunks(2)) {
        let digit = |b: u8| if b <= b'9' { b - b'0' } else { b - b'a' + 10 };
        *byte = digit(pair[0]) << 4 | digit(pair[1]);
    }
    Some(bytes)
}

/// Why a text isn't the id that was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadId(pub String);

impl fmt::Display for BadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for BadId {}

fn quoted(text: &str) -> String {
    let short: String = text.chars().take(40).collect();
    format!("{short:?}")
}

/// What an id is of.
pub trait Kind: 'static {
    /// What its text starts with; empty for a name somebody chose.
    const PREFIX: &'static str;
    /// For a sentence: "a tab".
    const WHAT: &'static str;
    /// Its name in TypeScript and in the schema.
    const TYPE: &'static str;
    type Local: Local;
}

/// The part of an id that counts on its own machine.
pub trait Local: Clone + Eq + Ord + Hash + fmt::Debug + fmt::Display {
    const PATTERN: &'static str;
    const TYPESCRIPT: &'static str;
    fn read(text: &str) -> Option<Self>;
}

/// Counted from 1, and within what a number written as a text can be: `number`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Seq(u64);

impl Seq {
    /// # Panics
    /// If it is 0 or over 19 digits. No counter gets there.
    pub fn new(n: u64) -> Self {
        assert!((1..=DIGITS_MAX).contains(&n), "{n} isn't counted from 1, or has over 19 digits");
        Self(n)
    }
    pub fn get(self) -> u64 {
        self.0
    }
}
impl From<u64> for Seq {
    fn from(n: u64) -> Self {
        Self::new(n)
    }
}
impl fmt::Display for Seq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl Local for Seq {
    const PATTERN: &'static str = "[1-9][0-9]{0,18}";
    const TYPESCRIPT: &'static str = "${number}";
    fn read(text: &str) -> Option<Self> {
        digits(text).filter(|n| *n > 0).map(Self)
    }
}

/// A name somebody else chose: a harness's own id of a conversation, a job's, a plugin's.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name(String);

impl Name {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl Local for Name {
    const PATTERN: &'static str = "[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}";
    const TYPESCRIPT: &'static str = "${string}";
    fn read(text: &str) -> Option<Self> {
        let first = text.bytes().next()?;
        let plain = text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b));
        (first.is_ascii_alphanumeric() && plain && text.len() <= ID_BYTES_MAX).then(|| Self(text.into()))
    }
}

/// An id of one kind, on this machine or on another.
pub struct Id<K: Kind> {
    /// Left out for this machine: of the core that reads it.
    pub machine: Option<MachineId>,
    pub local: K::Local,
    kind: PhantomData<fn() -> K>,
}

impl<K: Kind> Id<K> {
    pub fn here(local: impl Into<K::Local>) -> Self {
        Self { machine: None, local: local.into(), kind: PhantomData }
    }
    pub fn on(machine: MachineId, local: impl Into<K::Local>) -> Self {
        Self { machine: Some(machine), local: local.into(), kind: PhantomData }
    }
}

impl<K: Kind<Local = Name>> Id<K> {
    pub fn named(name: &str) -> Result<Self, BadId> {
        let id: Self = format!("{}{name}", K::PREFIX).parse()?;
        if id.machine.is_some() { Err(BadId(format!("{} can't have an @", quoted(name)))) } else { Ok(id) }
    }
}

impl<K: Kind> Clone for Id<K> {
    fn clone(&self) -> Self {
        Self { machine: self.machine, local: self.local.clone(), kind: PhantomData }
    }
}
impl<K: Kind> Copy for Id<K> where K::Local: Copy {}
impl<K: Kind> PartialEq for Id<K> {
    fn eq(&self, other: &Self) -> bool {
        self.machine == other.machine && self.local == other.local
    }
}
impl<K: Kind> Eq for Id<K> {}
impl<K: Kind> PartialOrd for Id<K> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<K: Kind> Ord for Id<K> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.machine, &self.local).cmp(&(other.machine, &other.local))
    }
}
impl<K: Kind> Hash for Id<K> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (self.machine, &self.local).hash(state);
    }
}
impl<K: Kind> fmt::Debug for Id<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl<K: Kind> fmt::Display for Id<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", K::PREFIX, self.local)?;
        self.machine.map_or(Ok(()), |machine| write!(f, "@{machine}"))
    }
}

impl<K: Kind> FromStr for Id<K> {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        let (own, machine) = match text.split_once('@') {
            Some((own, machine)) => (own, Some(machine.parse()?)),
            None => (text, None),
        };
        // A name somebody chose can begin like one of ours: `run_tests` is a job.
        let of_another = KINDS.iter().find(|(prefix, _)| !K::PREFIX.is_empty() && *prefix != K::PREFIX && own.starts_with(prefix));
        if let Some((_, what)) = of_another {
            return Err(BadId(format!("{} is {what}, and {} is wanted", quoted(text), K::WHAT)));
        }
        let local = own.strip_prefix(K::PREFIX).and_then(K::Local::read);
        let local = local.ok_or_else(|| BadId(format!("{} isn't {}{}", quoted(text), K::WHAT, K::hint())))?;
        Ok(Self { machine, local, kind: PhantomData })
    }
}

trait Hint: Kind {
    fn hint() -> String {
        if Self::PREFIX.is_empty() { String::new() } else { format!(": that starts with {}", Self::PREFIX) }
    }
}
impl<K: Kind> Hint for K {}

impl<K: Kind> Serialize for Id<K> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}
impl<'de, K: Kind> Deserialize<'de> for Id<K> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        String::deserialize(from)?.parse().map_err(D::Error::custom)
    }
}

macro_rules! kinds {
    ($( $(#[$m:meta])* $id:ident = $kind:ident $prefix:literal $what:literal $local:ty; )*) => {
        $(
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub enum $kind {}
            impl Kind for $kind {
                const PREFIX: &'static str = $prefix;
                const WHAT: &'static str = $what;
                const TYPE: &'static str = stringify!($id);
                type Local = $local;
            }
            $(#[$m])*
            pub type $id = Id<$kind>;
        )*
        /// Every kind whose text tells what it is.
        const KINDS: &[(&str, &str)] = &{
            const ALL: &[(&str, &str)] = &[$( ($prefix, $what) ),*];
            const COUNT: usize = { let (mut n, mut i) = (0, 0); while i < ALL.len() { if !ALL[i].0.is_empty() { n += 1; } i += 1; } n };
            let mut some = [("", ""); COUNT];
            let (mut n, mut i) = (0, 0);
            while i < ALL.len() { if !ALL[i].0.is_empty() { some[n] = ALL[i]; n += 1; } i += 1; }
            some
        };
    };
}

kinds! {
    ProjectId = Project "prj_" "a project" Seq;
    SessionId = Session "ses_" "a session" Seq;
    TabId = Tab "tab_" "a tab" Seq;
    PaneId = Pane "pane_" "a pane" Seq;
    /// The divider between two panes.
    SplitId = Split "split_" "a divider" Seq;
    /// An open file's text: one for each file, whoever looks at it.
    DocId = Doc "doc_" "a document" Seq;
    CommentId = Comment "com_" "a comment" Seq;
    /// Something the user is asked: a confirmation, a question of an agent, a dialog it stands at.
    AskId = Ask "ask_" "a question to the user" Seq;
    DownloadId = Download "dl_" "a download" Seq;
    NoticeId = Notice "ntc_" "a notice" Seq;
    /// A file or folder in the Trash that can come back.
    TrashId = Trash "trash_" "a trashed file" Seq;
    /// A batch of comments on its way to an agent.
    AttachmentId = Attachment "att_" "an attachment" Seq;
    /// An agent: in a tab, a subagent, or on a stdio channel.
    AgentId = Agent "agt_" "an agent" Seq;
    /// Work an agent started: a command, a watch, a timer, a subagent.
    TaskId = Task "task_" "a task" Seq;
    /// A message from one agent to another. A reply names it.
    MailId = Mail "mail_" "a message" Seq;
    /// A command a plugin runs.
    ExecId = Exec "exec_" "a plugin's command" Seq;
    /// One change in the ledger.
    ChangeId = Change "chg_" "a change" Seq;
    /// A conversation, by its harness's own id.
    ConversationId = Conversation "conv_" "a conversation" Name;
    /// One run of a job.
    RunId = Run "run_" "a run" Name;
    /// A note in memory. What changes one names its revision, too: `memory::NoteRef`.
    NoteId = Note "note_" "a note" Name;
    /// What happened in a project, or with Atlas, entry by entry: `memory::{EntryRef, BlockRef}`.
    TimelineId = Timeline "tl_" "a timeline" Name;
    GrantId = Grant "grant_" "a grant" Name;
    ProposalId = Proposal "prop_" "a proposal" Name;
    /// A proposal the user turned down for good.
    RejectionId = Rejection "rej_" "a rejected proposal" Name;
    DockId = Dock "dock_" "a Dry Dock" Name;
    RecipeId = Recipe "recipe_" "a Dry Dock recipe" Name;
    TemplateId = Template "tpl_" "a setup template" Name;
    /// A rule for a harness that somebody saved. The row it is for can have several.
    RuleId = Rule "rule_" "a rule" Name;
    /// What was put away when something was taken over from a harness.
    AdoptionId = Adoption "adopt_" "a backup" Name;
    /// A paired browser.
    DeviceId = Device "dev_" "a paired browser" Name;
    /// A job, by its note's id.
    JobId = Job "" "a job" Name;
    /// A service: `u/web` is the user's, `p/<plugin>/server` a plugin's.
    ServiceId = Service "" "a service" Name;
    PluginId = Plugin "" "a plugin" Name;
    SkillId = Skill "" "a skill" Name;
}

/// A sandbox. No launch makes one yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SandboxId(Seq);

impl SandboxId {
    pub fn new(n: impl Into<Seq>) -> Self {
        Self(n.into())
    }
}

impl fmt::Display for SandboxId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "box_{}", self.0)
    }
}
impl FromStr for SandboxId {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        let id = text.strip_prefix("box_").and_then(Seq::read).map(Self);
        id.ok_or_else(|| BadId(format!("{} isn't a sandbox: that starts with box_", quoted(text))))
    }
}

/// Which epoch of a core's store. A new one begins when the store may lack something that was in it: after a reboot,
/// when it was put back, and when old requests were cleaned out of it. Not the run of the core: `view::ViewRev`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StoreEpoch(pub u64);

impl fmt::Display for StoreEpoch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}
impl FromStr for StoreEpoch {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        hex(text).map(|bytes| Self(u64::from_be_bytes(bytes))).ok_or_else(|| BadId(format!("an epoch is 16 digits 0-9 a-f, not {}", quoted(text))))
    }
}

/// Which run of a client: one start of a program, or one loading of a page. It is random, and never used again. The hello
/// says it (`hello::ClientRun`), and it is the client's own part of its request ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClientId(pub u64);

impl fmt::Display for ClientId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}
impl FromStr for ClientId {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        hex(text).map(|bytes| Self(u64::from_be_bytes(bytes))).ok_or_else(|| BadId(format!("a run of a client is 16 digits 0-9 a-f, not {}", quoted(text))))
    }
}

/// One request, chosen by the client and never used again: the epoch of the core's store when it was sent
/// (`Welcome::store_epoch`), which run of the client, and how many it sent. After a lost connection the client asks
/// what became of it by this id, and a request that comes twice is known by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestId {
    pub epoch: StoreEpoch,
    /// `ClientId`, of the run that the link is of.
    pub client: u64,
    pub seq: Seq,
}

impl RequestId {
    /// Whether a store of epoch `now` that has nothing of this request can be sure that it never ran. Of another
    /// epoch it can't: whoever asks is told `unknown` (`RequestOutcomeReply::of_missing`), and the command isn't
    /// started if it comes again (`Request::may_start`).
    pub fn never_ran(self, now: StoreEpoch) -> bool {
        self.epoch == now
    }
}
impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "req_{}_{:016x}_{}", self.epoch, self.client, self.seq)
    }
}
impl FromStr for RequestId {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        let read = || {
            let (epoch, rest) = text.strip_prefix("req_")?.split_once('_')?;
            let (client, seq) = rest.split_once('_')?;
            Some(Self { epoch: epoch.parse().ok()?, client: u64::from_be_bytes(hex(client)?), seq: Seq::read(seq)? })
        };
        read().ok_or_else(|| BadId(format!("{} isn't a request: that is req_, the store's epoch, _, 16 digits 0-9 a-f, _ and a number", quoted(text))))
    }
}

macro_rules! as_text {
    ($t:ty, $pattern:literal) => {
        impl Serialize for $t {
            fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                to.collect_str(self)
            }
        }
        impl<'de> Deserialize<'de> for $t {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                String::deserialize(from)?.parse().map_err(D::Error::custom)
            }
        }
        $crate::id::export_text!($t, stringify!($t), "string", $pattern);
        $crate::id::no_ids!($t);
    };
}

/// The TypeScript and schema of a type that is a text on the wire.
macro_rules! export_text {
    ($t:ty, $name:expr, $typescript:expr, $pattern:expr) => {
        $crate::id::export_as!($t, $name, $typescript, { "type": "string", "pattern": $pattern });
    };
}

/// The TypeScript and schema of a type with a reader of its own.
macro_rules! export_as {
    ($t:ty, $name:expr, $typescript:expr, $schema:tt) => {
        #[cfg(feature = "export")]
        impl ts_rs::TS for $t {
            type WithoutGenerics = Self;
            type OptionInnerType = Self;
            fn name(_: &ts_rs::Config) -> String {
                $name.into()
            }
            fn inline(_: &ts_rs::Config) -> String {
                $typescript.into()
            }
            fn decl(_: &ts_rs::Config) -> String {
                format!("type {} = {};", $name, $typescript)
            }
            fn decl_concrete(cfg: &ts_rs::Config) -> String {
                Self::decl(cfg)
            }
            fn output_path() -> Option<std::path::PathBuf> {
                Some(format!("{}.ts", $name).into())
            }
        }
        #[cfg(feature = "export")]
        impl schemars::JsonSchema for $t {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                $name.into()
            }
            fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                schemars::json_schema!($schema)
            }
        }
    };
}

/// The ids in a value: of what is on which machine.
pub trait HasIds {
    fn each_id(&mut self, see: SeeId<'_>);
}
/// What is done with each: it is shown the machine the id names.
pub type SeeId<'a> = &'a mut dyn FnMut(&mut Option<MachineId>);

impl<K: Kind> HasIds for Id<K> {
    fn each_id(&mut self, see: SeeId<'_>) {
        see(&mut self.machine);
    }
}
impl<T: HasIds> HasIds for Option<T> {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.iter_mut().for_each(|it| it.each_id(see));
    }
}
impl<T: HasIds> HasIds for Vec<T> {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.iter_mut().for_each(|it| it.each_id(see));
    }
}
impl<T: HasIds> HasIds for Box<T> {
    fn each_id(&mut self, see: SeeId<'_>) {
        (**self).each_id(see);
    }
}
/// Its keys are words, never ids.
impl<K: Ord, T: HasIds> HasIds for std::collections::BTreeMap<K, T> {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.values_mut().for_each(|it| it.each_id(see));
    }
}

macro_rules! no_ids {
    ($($t:ty),* $(,)?) => { $(
        impl $crate::id::HasIds for $t {
            fn each_id(&mut self, _: $crate::id::SeeId<'_>) {}
        }
    )* };
}
// (`u64`, `i64` and `serde_json::Value` aren't here on purpose: `number`, `json::Json`)
no_ids!(bool, u8, u16, u32, i32, f64, String, std::num::NonZeroU16);
pub(crate) use {as_text, export_as, export_text, no_ids};

as_text!(MachineId, "^[0-9a-f]{16}$");
as_text!(SandboxId, "^box_[1-9][0-9]{0,18}$");
as_text!(StoreEpoch, "^[0-9a-f]{16}$");
as_text!(ClientId, "^[0-9a-f]{16}$");
as_text!(RequestId, "^req_[0-9a-f]{16}_[0-9a-f]{16}_[1-9][0-9]{0,18}$");

/// A value names things on two machines, or on a third one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixedMachines;

/// The one machine a command is for: `None` is this one. A command naming things of two is for nobody.
pub fn machine_of(value: &mut impl HasIds) -> Result<Option<MachineId>, MixedMachines> {
    let mut found: Option<Option<MachineId>> = None;
    let mut mixed = false;
    value.each_id(&mut |machine| mixed |= *found.get_or_insert(*machine) != *machine);
    if mixed { Err(MixedMachines) } else { Ok(found.flatten()) }
}

/// Whether an id in it names another machine. **Then it is on that one,** whether or not anybody here knows its session or its project.
pub fn is_on_another_machine(mut what: impl HasIds) -> bool {
    let mut is = false;
    what.each_id(&mut |machine| is |= machine.is_some());
    is
}

/// What this machine was told by `from`, in which `from`'s own ids name nobody: now they name it. `from`
/// can't speak of a third machine, nor of this one.
pub fn told_by(from: MachineId, value: &mut impl HasIds) -> Result<(), MixedMachines> {
    let mut third = false;
    value.each_id(&mut |machine| third |= machine.replace(from).is_some());
    if third { Err(MixedMachines) } else { Ok(()) }
}

/// The other way: what is sent to `to`, whose own ids name nobody there.
pub fn addressed_to(to: MachineId, value: &mut impl HasIds) -> Result<(), MixedMachines> {
    let mut elsewhere = false;
    value.each_id(&mut |machine| elsewhere |= machine.take() != Some(to));
    if elsewhere { Err(MixedMachines) } else { Ok(()) }
}

#[cfg(feature = "export")]
impl<K: Kind> ts_rs::TS for Id<K> {
    type WithoutGenerics = Self;
    type OptionInnerType = Self;
    fn name(_: &ts_rs::Config) -> String {
        K::TYPE.into()
    }
    fn inline(_: &ts_rs::Config) -> String {
        if K::PREFIX.is_empty() {
            return "string".into();
        }
        let local = format!("{}{}", K::PREFIX, K::Local::TYPESCRIPT);
        format!("`{local}` | `{local}@${{string}}`")
    }
    fn decl(cfg: &ts_rs::Config) -> String {
        format!("type {} = {};", K::TYPE, Self::inline(cfg))
    }
    fn decl_concrete(cfg: &ts_rs::Config) -> String {
        Self::decl(cfg)
    }
    fn output_path() -> Option<std::path::PathBuf> {
        Some(format!("{}.ts", K::TYPE).into())
    }
}
#[cfg(feature = "export")]
impl<K: Kind> schemars::JsonSchema for Id<K> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        K::TYPE.into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let pattern = format!("^{}{}(@[0-9a-f]{{16}})?$", K::PREFIX, K::Local::PATTERN);
        schemars::json_schema!({ "type": "string", "pattern": pattern })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macros::args;
    use proptest::prelude::*;

    const THERE: MachineId = MachineId([0x3f, 0x9a, 0x0c, 0x11, 0xd2, 0xe4, 0xb5, 0xa6]);
    const THIRD: MachineId = MachineId([1; 8]);

    #[test]
    fn an_id_reads_as_what_it_is() {
        assert_eq!(TabId::here(12).to_string(), "tab_12");
        assert_eq!(TabId { machine: Some(THERE), ..TabId::here(12) }.to_string(), "tab_12@3f9a0c11d2e4b5a6");
        assert_eq!("conv_0199-ab:c/d.e".parse::<ConversationId>().unwrap().local.as_str(), "0199-ab:c/d.e");
        assert_eq!("u/web".parse::<ServiceId>().unwrap(), ServiceId::named("u/web").unwrap());
        assert!(ServiceId::named("u/web@3f9a0c11d2e4b5a6").is_err());
    }

    #[test]
    fn the_wrong_kind_is_told_so() {
        assert_eq!("ses_3".parse::<TabId>().unwrap_err().0, "\"ses_3\" is a session, and a tab is wanted");
        assert_eq!("12".parse::<TabId>().unwrap_err().0, "\"12\" isn't a tab: that starts with tab_");
        for (prefix, _) in KINDS {
            let name = format!("{prefix}tests");
            assert_eq!(name.parse::<JobId>().unwrap().to_string(), name, "what a person calls a job is up to them");
        }
        assert!("tab_3".parse::<ConversationId>().is_err());
    }

    #[test]
    fn near_misses_are_refused() {
        for bad in [
            "",
            "tab_",
            "tab_0",
            "tab_01",
            "tab_-1",
            "tab_+1",
            "tab_1 ",
            " tab_1",
            "TAB_1",
            "tab_1@",
            "tab_1@3F9A0C11D2E4B5A6",
            "tab_1@3f9a",
            "tab_1@3f9a0c11d2e4b5a6@3f9a0c11d2e4b5a6",
            "tab_10000000000000000000",
            "tab_١",
        ] {
            assert!(bad.parse::<TabId>().is_err(), "{bad}");
        }
        for bad in ["", "-a", "a b", "a\n", "a@b", "ä", ".hidden", "../up"] {
            assert!(bad.parse::<JobId>().is_err(), "{bad}");
        }
        assert!("a".repeat(ID_BYTES_MAX).parse::<JobId>().is_ok());
        assert!("a".repeat(ID_BYTES_MAX + 1).parse::<JobId>().is_err());
    }

    #[test]
    fn no_kind_starts_like_another() {
        for (i, (a, _)) in KINDS.iter().enumerate() {
            for (b, _) in &KINDS[i + 1..] {
                assert!(!a.starts_with(b) && !b.starts_with(a), "{a} {b}");
            }
        }
    }

    args! { pub struct Some3 { tab: TabId, others: Vec<PaneId> ; job: JobId } }

    fn some(a: Option<MachineId>, b: Option<MachineId>, c: Option<MachineId>) -> Some3 {
        Some3 { tab: TabId { machine: a, ..TabId::here(1) }, others: vec![PaneId { machine: b, ..PaneId::here(2) }], job: Some(JobId { machine: c, ..JobId::named("sweep").unwrap() }) }
    }

    #[test]
    fn a_command_is_for_one_machine() {
        assert_eq!(machine_of(&mut some(None, None, None)), Ok(None));
        assert_eq!(machine_of(&mut some(Some(THERE), Some(THERE), Some(THERE))), Ok(Some(THERE)));
        for mixed in [some(None, Some(THERE), None), some(Some(THERE), Some(THERE), None), some(Some(THERE), Some(THIRD), Some(THERE))] {
            assert_eq!(machine_of(&mut mixed.clone()), Err(MixedMachines));
            assert_eq!(addressed_to(THERE, &mut mixed.clone()), Err(MixedMachines));
            assert_eq!(told_by(THERE, &mut mixed.clone()), Err(MixedMachines));
        }
    }

    #[test]
    fn what_a_machine_says_is_about_itself() {
        let mut value = some(None, None, None);
        told_by(THERE, &mut value).unwrap();
        assert_eq!(value, some(Some(THERE), Some(THERE), Some(THERE)));
        assert_eq!(told_by(THERE, &mut value.clone()), Err(MixedMachines), "it can't name a machine, not even itself");
        addressed_to(THERE, &mut value).unwrap();
        assert_eq!(value, some(None, None, None));
    }

    proptest! {
        #[test]
        fn ids_come_back_as_they_were(n in 1..=DIGITS_MAX, machine in any::<Option<[u8; 8]>>(), name in "[A-Za-z0-9][A-Za-z0-9._:/-]{0,40}", client in any::<u64>(), epoch in any::<u64>()) {
            let tab = TabId { machine: machine.map(MachineId), ..TabId::here(n) };
            prop_assert_eq!(tab.to_string().parse(), Ok(tab));
            if let Ok(chat) = ConversationId::named(&name) {
                let chat = ConversationId { machine: machine.map(MachineId), ..chat };
                prop_assert_eq!(chat.to_string().parse(), Ok(chat));
            }
            let request = RequestId { epoch: StoreEpoch(epoch), client, seq: n.into() };
            prop_assert_eq!(request.to_string().parse(), Ok(request));
            prop_assert_eq!(ClientId(client).to_string().parse(), Ok(ClientId(client)));
            prop_assert!(request.to_string().contains(&ClientId(client).to_string()));
        }
    }
}
