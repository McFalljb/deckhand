//! Made-up values of every wire type, for the round-trip tests. A value is read off a list of random
//! bytes, so proptest can shrink one that fails by shortening the list.

use std::collections::BTreeMap;

use crate::{
    activity::NonEmpty,
    agent::TaskOutputFact,
    command::{
        automation::{PluginPropose, ServiceSave, StyleMatch},
        files::{DocEdit, DocImage, FileSearch, FileShow},
        library::{AgentProfileCreate, MemoryTimeline, SkillGraduate, SkillOp, SkillScope, SkillWrite, ToolScope},
        pages::{AppCall, AppInput, BrowserPress, BrowserScroll, BrowserType, OneOffApp, Point, Rect},
    },
    frame::Grid,
    id::{ClientId, Id, Kind, Local, MachineId, Name, RequestId, SandboxId, Seq, StoreEpoch},
    json::{Json, Typed},
    limits::{COLUMNS_MAX, ROWS_MAX, SEARCH_BYTES_MAX},
    message::PaneRoom,
    number::{Count, Positive, Serial, TimerMs},
    plugin::{ServiceSpec, StyledKind},
    settings::{CloseConfirm, TabKind},
    text::{AccountName, AppLine, FileArg, GuestPath, HarnessId, Heading, HostPath, Line, PromptLine, Secret, Sha256, SocketAddress, SomeLine, SomeText, Text, Wall, WebAddress},
    which::{OrAll, ThesePlaces},
};

pub trait Sample {
    fn sample(from: &mut Source) -> Self;
}

/// What makes a made-up value fit its type's rule. Most have none; `checked!` types have one below.
pub trait Mend: Sized {
    fn mended(self) -> Self {
        self
    }
}
impl<T> Mend for T {}

impl Grid {
    pub fn mended(self) -> Self {
        Self { cols: self.cols.clamp(1, COLUMNS_MAX), rows: self.rows.clamp(1, ROWS_MAX), ..self }
    }
}
impl PaneRoom {
    pub fn mended(self) -> Self {
        let Self { width, height, cell_w, cell_h, around_w, around_h } = self;
        let room = |points: f64| points.min(65_535.);
        Self { width: width.min(65_535), height: height.min(65_535), cell_w: cell_w.clamp(1., 1000.), cell_h: cell_h.clamp(1., 1000.), around_w: room(around_w), around_h: room(around_h) }
    }
}
impl TaskOutputFact {
    pub fn mended(self) -> Self {
        self
    }
}
impl DocImage {
    pub fn mended(self) -> Self {
        self
    }
}
impl DocEdit {
    pub fn mended(self) -> Self {
        self
    }
}
impl AppCall {
    pub fn mended(self) -> Self {
        let method = if self.check().is_ok() { self.method } else { "game.move:up/2".into() };
        Self { method, ..self }
    }
}
impl AppInput {
    pub fn mended(self) -> Self {
        let events = [r#"{"event":"key","action":"down","key":"w"}"#, r#"{"x":1e2,"event":"move","y":-0.5}"#].map(|event| serde_json::from_str(event).unwrap());
        Self { events: NonEmpty::new(events[..self.events.as_slice().len().min(2)].to_vec()).unwrap(), ..self }
    }
}
impl OneOffApp {
    pub fn mended(self) -> Self {
        Self { argv: ["mkdocs".into()].into_iter().chain(self.argv).collect(), ..self }
    }
}
impl BrowserType {
    pub fn mended(self) -> Self {
        self
    }
}
impl BrowserPress {
    pub fn mended(self) -> Self {
        self
    }
}
impl BrowserScroll {
    pub fn mended(self) -> Self {
        let dy = if self.check().is_ok() { self.dy } else { Some(-300.0) };
        Self { dy, ..self }
    }
}
impl Rect {
    pub fn mended(self) -> Self {
        Self { w: self.w + 1.0, h: self.h + 0.5, ..self }
    }
}
impl Point {
    pub fn mended(self) -> Self {
        self
    }
}
impl MemoryTimeline {
    pub fn mended(self) -> Self {
        if self.check().is_ok() { self } else { Self { timeline: None, project: None, pending: None, ..self } }
    }
}
impl FileSearch {
    pub fn mended(self) -> Self {
        Self { text: Text::new(self.text.as_str().replace(['\n', '\r'], " ")).expect("a text").cut(SEARCH_BYTES_MAX) }
    }
}
impl FileShow {
    pub fn mended(self) -> Self {
        let line = self.line.filter(|_| self.anchor.is_none());
        Self { line, ..self }
    }
}
impl crate::plugin::PluginBundle {
    pub fn mended(mut self) -> Self {
        if self.check().is_err() {
            self.local = true;
            self.plugin.machine = None;
        }
        self
    }
}
impl PluginPropose {
    pub fn mended(mut self) -> Self {
        self.files.insert("plugin.toml".into(), "id = \"word-count\"".into());
        self
    }
}
impl StyleMatch {
    pub fn mended(self) -> Self {
        let kind = self.kind.or(self.id.is_none().then_some(StyledKind::File));
        Self { kind, ..self }
    }
}
impl SkillWrite {
    pub fn mended(self) -> Self {
        let scope = self.scope.or((self.op == SkillOp::Add).then_some(OrAll::ALL));
        let version = self.version.or((self.hash.is_none()).then_some(Positive::new(3).unwrap()));
        Self { scope, version, ..self }
    }
}
impl SkillGraduate {
    pub fn mended(self) -> Self {
        let version = self.version.or((self.hash.is_none()).then_some(Positive::new(3).unwrap()));
        Self { version, ..self }
    }
}
impl SkillScope {
    pub fn mended(self) -> Self {
        let atlas_may_change = if self.check().is_ok() { self.atlas_may_change } else { Some(true) };
        Self { atlas_may_change, ..self }
    }
}
impl AgentProfileCreate {
    pub fn mended(self) -> Self {
        let mut fields = self.fields.unwrap_or_default();
        fields.harnesses.get_or_insert(OrAll::ALL);
        Self { fields: Some(fields), ..self }
    }
}
impl ToolScope {
    pub fn mended(self) -> Self {
        let named = self.check().is_ok();
        let harnesses = if named { self.harnesses } else { NonEmpty::new(vec![HarnessId::new("pi").unwrap()]) };
        Self { harnesses, ..self }
    }
}
impl ThesePlaces {
    pub fn mended(self) -> Self {
        let projects = if self.check().is_ok() { self.projects } else { NonEmpty::new(vec![Id::here(2)]) };
        Self { projects, ..self }
    }
}
impl CloseConfirm {
    pub fn mended(self) -> Self {
        let harness = self.harness.filter(|_| self.kind == TabKind::Agent);
        Self { harness, ..self }
    }
}
impl ServiceSave {
    pub fn mended(self) -> Self {
        self
    }
}
impl ServiceSpec {
    pub fn mended(self) -> Self {
        let fits = |text: &String| !text.is_empty();
        let port = self.ports.iter().flatten().next().map_or(8787, |port| (*port).max(1024));
        let (argv, cmd) = if self.cmd.as_ref().is_some_and(fits) { (None, self.cmd) } else { (Some(vec!["mkdocs".into(), "".into()]), None) };
        Self {
            argv,
            cmd,
            pass_env: self.pass_env.map(|names| names.iter().map(|_| "_KEY1".into()).collect()),
            ports: Some(vec![port]),
            open: self.open.map(|_| format!("http://[::1]:{port}/x?y#z")),
            health: self.health.map(|_| format!("tcp:{port}")),
            ..self
        }
    }
}

pub struct Source {
    bytes: Vec<u8>,
}

impl Source {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }
    pub fn byte(&mut self) -> u8 {
        self.bytes.pop().unwrap_or(0)
    }
    pub fn number(&mut self) -> u64 {
        // Small ones and the largest: what lies between behaves like them.
        match self.byte() {
            255 => u64::MAX,
            254 => (1 << 53) + 1,
            small => u64::from(small),
        }
    }
    pub fn one_of<T: Copy>(&mut self, of: &[T]) -> T {
        of[(usize::from(self.byte()) << 8 | usize::from(self.byte())) % of.len()]
    }
    fn word(&mut self) -> &'static str {
        self.one_of(&["a", "x-1", "src", "Fix the build", "ä€𝄞", "\"quoted\\\"", "0", "type"])
    }
}

macro_rules! samples {
    ($( $t:ty: $from:ident => $make:expr; )*) => { $(
        impl Sample for $t { fn sample($from: &mut Source) -> Self { $make } }
    )* };
}

samples! {
    bool: from => from.byte() % 2 == 1;
    u8: from => from.byte();
    u16: from => from.number() as u16;
    u32: from => from.number() as u32;
    Count: from => { let n = from.number(); Count::new(n).unwrap_or(Count::MAX) };
    Positive: from => Positive::new((from.number() as u32).max(1)).unwrap();
    TimerMs: from => TimerMs::new((from.number() as u32).clamp(TimerMs::MIN.get(), TimerMs::MAX.get())).unwrap();
    Serial: from => { let n = from.number(); Serial::new(n).unwrap_or(Serial::MAX) };
    i32: from => from.number() as i32;
    // (few of them are exact in binary)
    f64: from => from.number() as u32 as f64 / 997.0;
    String: from => from.word().into();
    Typed: from => Typed::of(&Json::sample(from));
    Json: from => serde_json::from_str(from.one_of(&[r#"{"b":[1,"ä",null],"a":{"deep":true}}"#, "{}", r#"{"z":0,"b":18446744073709551617}"#])).unwrap();
    Line: from => Line::new(from.word()).unwrap();
    PromptLine: from => PromptLine::new(from.word()).unwrap();
    AppLine: from => AppLine::new(from.word()).unwrap();
    AccountName: from => AccountName::new(from.word()).unwrap();
    SomeLine: from => SomeLine::new(from.word()).unwrap();
    Heading: from => Heading::new(from.one_of(&["setup", "#setup", "a b", "ä"])).unwrap();
    WebAddress: from => WebAddress::new(from.one_of(&["example.com", "http://localhost:3000/?a=1&b='2'", "./setup.md"])).unwrap();
    SomeText: from => SomeText::new(format!("{}\n{}", from.word(), from.word())).unwrap();
    Text: from => Text::new(format!("{}\n{}", from.word(), from.word())).unwrap();
    HostPath: from => HostPath::new(format!("/{}", from.word())).unwrap();
    GuestPath: from => GuestPath::new(format!("/{}", from.word())).unwrap();
    FileArg: from => FileArg::new(from.one_of(&["src/a.rs", "/etc/hosts", "~/x", "@0123456789abcdef0123456789abcdef/a"])).unwrap();
    HarnessId: from => HarnessId::new(from.one_of(&["pi", "claude", "goose"])).unwrap();
    SocketAddress: from => SocketAddress::new(from.one_of(&["127.0.0.1:7433", "0.0.0.0:80", "[::1]:7433"])).unwrap();
    Secret: from => Secret::new(from.word());
    Sha256: from => Sha256([from.byte(); 32]);
    Wall: from => Wall::at(from.number() as i64);
    MachineId: from => MachineId([from.byte(); 8]);
    SandboxId: from => SandboxId::new(1 + u64::from(from.byte()));
    StoreEpoch: from => StoreEpoch(from.number());
    ClientId: from => ClientId(from.number());
    RequestId: from => RequestId { epoch: Sample::sample(from), client: from.number(), seq: Seq::new(1 + u64::from(from.byte())) };
    std::num::NonZeroU16: from => std::num::NonZeroU16::new(1 + u16::from(from.byte())).unwrap();
    std::num::NonZeroU32: from => std::num::NonZeroU32::new(1 + u32::from(from.byte())).unwrap();
}

trait SampleLocal: Local {
    fn sample_local(from: &mut Source) -> Self {
        Self::read(from.one_of(&["1", "7", "42", "9999999999999999999"])).unwrap()
    }
}
impl SampleLocal for Seq {}
impl SampleLocal for Name {}

impl<K: Kind> Sample for Id<K>
where
    K::Local: SampleLocal,
{
    fn sample(from: &mut Source) -> Self {
        let machine = Option::<MachineId>::sample(from);
        let mut id = Self::here(K::Local::sample_local(from));
        id.machine = machine;
        id
    }
}
impl<T: Sample> Sample for Option<T> {
    fn sample(from: &mut Source) -> Self {
        (from.byte() % 2 == 1).then(|| T::sample(from))
    }
}
impl<T: Sample> Sample for Vec<T> {
    fn sample(from: &mut Source) -> Self {
        (0..from.byte() % 3).map(|_| T::sample(from)).collect()
    }
}
impl<T: Sample> Sample for Box<T> {
    fn sample(from: &mut Source) -> Self {
        Box::new(T::sample(from))
    }
}
impl<K: Sample + Ord, T: Sample> Sample for BTreeMap<K, T> {
    fn sample(from: &mut Source) -> Self {
        (0..from.byte() % 3).map(|_| (K::sample(from), T::sample(from))).collect()
    }
}
