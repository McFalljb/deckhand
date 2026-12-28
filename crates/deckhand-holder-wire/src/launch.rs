//! What the core asks the holder to start.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::limits::{COLUMNS_MAX, DATA_MAX, LABEL_MAX, PATH_BYTES_MAX, ROWS_MAX};
use crate::message::{Code, Fault};

/// The kinds of child, by their number on the wire. An older holder refuses a number it doesn't know.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum Kind {
    /// It draws on a terminal.
    Terminal = 1,
    /// A managed service: no terminal, its output goes to its log.
    Service = 2,
    /// An agent that speaks a protocol over pipes.
    Stdio = 3,
}

/// Kept for the helper of a sandbox. No holder starts one yet, and the number may mean nothing else.
pub const SANDBOX_HELPER: u64 = 4;

impl Kind {
    pub const ALL: [Self; 3] = [Self::Terminal, Self::Service, Self::Stdio];

    pub fn of(number: u64) -> Result<Self, Fault> {
        Self::ALL
            .into_iter()
            .find(|k| *k as u64 == number)
            .ok_or(Fault(Code::Kind, if number == SANDBOX_HELPER { "sandbox helpers aren't started yet" } else { "a kind of child this holder doesn't know" }))
    }
}

/// A terminal's size: cells, and pixels in all (0 = not known).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
    pub width: u16,
    pub height: u16,
}

impl Size {
    /// A size a terminal can have. Everything that is read is asked this.
    pub fn fits(self) -> bool {
        (1..=COLUMNS_MAX).contains(&self.columns) && (1..=ROWS_MAX).contains(&self.rows)
    }
}

/// What limits the child. A service can require a receipt through its role. A field that isn't known here refuses the start, or a child would run
/// without a limit that the core believes it has. **So whatever limits a child goes in here:** anywhere else in a
/// launch, an older holder ignores what it doesn't know.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Confinement;

/// How the child is connected, by its kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    Terminal(Size),
    Service(Service),
    /// The program may only run after publishing who it is. Still `Kind::Service`.
    ReceiptedService(Service, Attempt),
    Stdio,
}

/// Require at least this holder revision before submitting `Role::ReceiptedService`. Never retry without its constraint.
pub const SERVICE_RECEIPT_REVISION: u32 = 3;
/// New service starts also require the independent log writer. Older running services remain attached.
pub const SERVICE_LOG_WRITER_REVISION: u32 = 4;

/// A private, never-reused directory created before submitting a service start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    pub directory: String,
    pub device: u64,
    pub inode: u64,
    pub attempt: u64,
}

/// A service's files. The holder opens both without following a link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    /// Where the dedicated writer appends its output.
    pub log: String,
    /// Locked for as long as the service or anything it started holds it. Locked already: it isn't started.
    pub run_lock: String,
    /// What was approved, for the line in the log that says when it started.
    pub spec: String,
}

/// A program to start. (There can be secrets in its arguments and its environment: they aren't printed.)
#[derive(Clone, PartialEq, Eq)]
pub struct Launch {
    /// The first is an absolute path; nothing is looked up.
    pub argv: Vec<String>,
    /// All of its environment, as `NAME=value`.
    pub env: Vec<String>,
    /// An absolute path, or empty for the holder's own.
    pub cwd: String,
    /// The core's own name for it, given back in its record.
    pub label: String,
    pub role: Role,
    pub confinement: Confinement,
}

impl fmt::Debug for Launch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let program = self.argv.first().and_then(|program| program.rsplit('/').next()).unwrap_or_default();
        write!(f, "Launch({program}, with {} arguments and {} variables)", self.argv.len().saturating_sub(1), self.env.len())
    }
}

#[derive(Serialize, Deserialize)]
struct Written {
    argv: Vec<String>,
    env: Vec<String>,
    cwd: String,
    label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<Size>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    service: Option<Service>,
    /// Always there, so that a misspelled one is missing and not ignored.
    #[serde(default, deserialize_with = "object")]
    confinement: Limits,
}

// Never put the receipt in `service`: an older holder would silently ignore it there.
#[derive(Default, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Limits {
    #[default]
    Missing,
    Receipt {
        #[serde(deserialize_with = "object")]
        service_receipt: Attempt,
    },
    Other(serde_json::Map<String, serde_json::Value>),
}

// Serde also accepts a struct as a positional array. Here the field names are part of the safety check.
fn object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(de: D) -> Result<T, D::Error> {
    use serde::de::{
        MapAccess, Visitor,
        value::{MapAccessDeserializer, UnitDeserializer},
    };
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
        type Value = T;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("named limits")
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<T, E> {
            T::deserialize(UnitDeserializer::new())
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
            T::deserialize(MapAccessDeserializer::new(map))
        }
    }
    de.deserialize_any(Object(std::marker::PhantomData))
}

impl Launch {
    pub fn kind(&self) -> Kind {
        match self.role {
            Role::Terminal(_) => Kind::Terminal,
            Role::Service(_) | Role::ReceiptedService(..) => Kind::Service,
            Role::Stdio => Kind::Stdio,
        }
    }

    pub(crate) fn write(&self) -> Result<Vec<u8>, Fault> {
        self.check()?;
        let Self { argv, env, cwd, label, role, confinement: Confinement } = self.clone();
        let mut limits = Limits::Other(serde_json::Map::new());
        let (size, service) = match role {
            Role::Terminal(size) => (Some(size), None),
            Role::Service(service) => (None, Some(service)),
            Role::ReceiptedService(service, service_receipt) => {
                limits = Limits::Receipt { service_receipt };
                (None, Some(service))
            }
            Role::Stdio => (None, None),
        };
        let written = Written { argv, env, cwd, label, size, service, confinement: limits };
        let data = serde_json::to_vec(&written).map_err(|_| bad("a launch that can't be written"))?;
        if data.len() > DATA_MAX { Err(bad("the arguments and the environment are too long")) } else { Ok(data) }
    }

    pub(crate) fn read(kind: u64, data: &[u8]) -> Result<Self, Fault> {
        let kind = Kind::of(kind)?; // first: of a kind it doesn't know it can't judge the rest
        let w: Written = serde_json::from_slice(data).map_err(|_| bad("a launch that can't be read"))?;
        let attempt = match w.confinement {
            Limits::Other(c) if c.is_empty() => None,
            Limits::Receipt { service_receipt } if kind == Kind::Service => Some(service_receipt),
            _ => return Err(Fault(Code::Confinement, "a limit this holder doesn't know, or none stated")),
        };
        let role = match kind {
            Kind::Terminal => Role::Terminal(w.size.ok_or(bad("a terminal without a size"))?),
            Kind::Service => {
                let service = w.service.ok_or(bad("a service without its files"))?;
                match attempt {
                    Some(attempt) => Role::ReceiptedService(service, attempt),
                    None => Role::Service(service),
                }
            }
            Kind::Stdio => Role::Stdio,
        };
        let launch = Self { argv: w.argv, env: w.env, cwd: w.cwd, label: w.label, role, confinement: Confinement };
        launch.check()?;
        Ok(launch)
    }

    /// What must hold before anything is started.
    pub fn check(&self) -> Result<(), Fault> {
        if !self.argv.first().is_some_and(|program| is_path(program)) {
            return Err(bad("the program isn't an absolute path"));
        }
        if !self.cwd.is_empty() && !is_path(&self.cwd) {
            return Err(bad("the folder isn't an absolute path"));
        }
        if self.argv.iter().any(|a| a.contains('\0')) {
            return Err(bad("an argument with a zero byte"));
        }
        if self.env.iter().any(|v| v.contains('\0') || v.find('=').is_none_or(|at| at == 0)) {
            return Err(bad("an environment entry that isn't NAME=value"));
        }
        if self.label.len() > LABEL_MAX {
            return Err(bad("the label is too long"));
        }
        match &self.role {
            Role::Terminal(size) if !size.fits() => Err(bad("a size no terminal has")),
            Role::ReceiptedService(_, a) if !is_path(&a.directory) || a.attempt == 0 || a.inode == 0 => Err(Fault(Code::Confinement, "invalid service receipt directory or attempt")),
            Role::Service(s) | Role::ReceiptedService(s, _) if !is_path(&s.log) || !is_path(&s.run_lock) => Err(bad("a service's file isn't an absolute path")),
            Role::Service(s) | Role::ReceiptedService(s, _) if s.spec.len() > LABEL_MAX || s.spec.contains(['\n', '\0']) => Err(bad("a service's spec that doesn't fit its line")),
            _ => Ok(()),
        }
    }
}

/// An absolute path that can be handed to the system.
pub(crate) fn is_path(path: &str) -> bool {
    path.starts_with('/') && path.len() <= PATH_BYTES_MAX && !path.contains('\0')
}

fn bad(why: &'static str) -> Fault {
    Fault(Code::Launch, why)
}
