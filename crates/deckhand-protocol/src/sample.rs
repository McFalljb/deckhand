//! Made-up values of every wire type, for the round-trip tests. A value is read off a list of random
//! bytes, so proptest can shrink one that fails by shortening the list.

use std::collections::BTreeMap;

use crate::{
    id::{Id, Kind, Local, MachineId, Name, RequestId, SandboxId},
    message::Final,
    table::Place,
    text::{AccountName, FileArg, GuestPath, HarnessId, HostPath, Line, Secret, Sha256, Text, Wall},
    view::ViewRev,
};

pub trait Sample {
    fn sample(from: &mut Source) -> Self;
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
            254 => 1 << 53,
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
    u64: from => from.number();
    i32: from => from.number() as i32;
    i64: from => from.number() as i64;
    f64: from => from.number() as u32 as f64 / 8.0;
    String: from => from.word().into();
    serde_json::Value: from => serde_json::json!({ "any": [from.number(), from.word(), null, { "deep": from.byte() > 127 }] });
    Line: from => Line::new(from.word()).unwrap();
    AccountName: from => AccountName::new(from.word()).unwrap();
    Text: from => Text::new(format!("{}\n{}", from.word(), from.word())).unwrap();
    HostPath: from => HostPath::new(format!("/{}", from.word())).unwrap();
    GuestPath: from => GuestPath::new(format!("/{}", from.word())).unwrap();
    FileArg: from => FileArg::new(from.one_of(&["src/a.rs", "/etc/hosts", "~/x", "@0123456789abcdef0123456789abcdef/a"])).unwrap();
    HarnessId: from => HarnessId::new(from.one_of(&["pi", "claude", "goose"])).unwrap();
    Secret: from => Secret::new(from.word());
    Sha256: from => Sha256([from.byte(); 32]);
    Place: from => Place(from.number() as u32);
    Wall: from => Wall(from.number() as i64);
    MachineId: from => MachineId([from.byte(); 8]);
    SandboxId: from => SandboxId(from.number());
    RequestId: from => RequestId { client: from.number(), seq: 1 + u64::from(from.byte()) };
    std::num::NonZeroU16: from => std::num::NonZeroU16::new(1 + u16::from(from.byte())).unwrap();
    std::num::NonZeroU32: from => std::num::NonZeroU32::new(1 + u32::from(from.byte())).unwrap();
}

trait SampleLocal: Local {
    fn sample_local(from: &mut Source) -> Self {
        Self::read(from.one_of(&["1", "7", "42", "9000000000"])).unwrap()
    }
}
impl SampleLocal for u64 {}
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

impl Sample for ViewRev {
    fn sample(from: &mut Source) -> Self {
        Self { epoch: from.number(), rev: from.number() }
    }
}
/// Of a command that replies nothing: what else a reply can be is asked of each command.
impl Sample for Final {
    fn sample(from: &mut Source) -> Self {
        if bool::sample(from) { Self::Ok { reply: serde_json::json!({}) } } else { Self::Refused { refusal: Sample::sample(from) } }
    }
}
