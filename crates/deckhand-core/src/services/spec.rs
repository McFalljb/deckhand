//! A service's `service.toml`: parsing, validation, normalization, slugs, paths, working folder, program resolution,
//! port checks, safe non-blocking file I/O, and secret redaction.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    ops::Range,
    sync::Arc,
};

use deckhand_files::{
    acts::{Hitch, Id, Kind, Thing},
    parsers::toml as toml_parser,
    save::{Saved, Why},
    secrets,
};
use deckhand_protocol::{
    command::files::{DiskHas, DiskHasNothing, OnDisk},
    error::{ErrorCode, Refusal},
    id::{PluginId, ServiceId},
    limits::{DOC_BYTES_MAX, SERVICE_TOML_BYTES_MAX},
    plugin::{RestartPolicy, ServiceSpec, StartPolicy},
    text::{Line, Sha256, unseen},
};
use serde_json::{Map, Number, Value as Json};
use sha2::Digest as _;
use toml_edit::{Item, Value as TomlValue};

use crate::{
    engine::io::{
        Save,
        files::{Files, Found, Item as FileItem, Last, New, NewFolder, NotDone, folders_above},
    },
    launch,
    model::{
        Model,
        place::{Place, Words},
    },
};

use super::approve::Owner;

/// Maximum persistent services per machine.
pub const SERVICES_MAX: usize = 32;
/// Maximum bytes in a service folder slug (`u/<slug>`).
const SLUG_BYTES_MAX: usize = 40;
/// Maximum bytes in the base slug so `-2`, `-3`, ... suffixes still fit within `SLUG_BYTES_MAX`.
const SLUG_BASE_MAX: usize = 36;
/// Shorter values appear in ordinary words and are not redacted as env secrets.
const SECRET_BYTES_MIN: usize = 4;

/// Login shells that do not accept POSIX `sh` syntax (`-l -c`).
const NON_POSIX_SHELLS: &[&str] = &["fish", "nu", "nushell", "xonsh", "elvish", "tcsh", "csh", "pwsh", "pwsh-preview", "powershell", "ysh", "ion", "murex", "rc", "es"];

/// A validated, normalized service spec ready for approval, port checks, and launch planning.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedSpec {
    pub raw: ServiceSpec,
    pub name: Line,
    pub description: Option<Line>,
    pub command: CommandLine,
    pub cwd: Option<String>,
    pub pass_env: Vec<String>,
    pub ports: Vec<u16>,
    pub open: Option<Line>,
    pub health_port: Option<u16>,
    pub restart: RestartPolicy,
    pub start: StartPolicy,
}

/// How a service starts its program: direct argv or a command line run by the login shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandLine {
    Argv(Vec<String>),
    Cmd(String),
}

/// A declared port that another service already owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortConflict {
    pub port: u16,
    pub owner: ServiceId,
    pub owner_name: Line,
}

/// An external process holding a declared port (reported to the user, never reclaimed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalPortOwner {
    pub pid: u32,
    pub name: Option<String>,
}

/// What a worker found when reading `<data>/services/<slug>/service.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecRead {
    Ok(Arc<str>),
    Missing,
    Refused(Words),
}

/// Immutable on-disk baseline for `<data>/services/<slug>/service.toml` captured before writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Image {
    /// No `service.toml` exists yet.
    Nothing,
    /// Existing regular `service.toml` pinned to its exact inode identity and SHA-256 content hash.
    File { is: Thing, hash: Sha256 },
}

/// Parses and validates a `service.toml` text: flat keys only, no sections, no NUL bytes, at most 64 KiB.
pub fn parse(toml: &str) -> Result<ParsedSpec, Refusal> {
    if toml.is_empty() {
        return Err(bad("service.toml is empty."));
    }
    if toml.len() > SERVICE_TOML_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "service.toml is larger than 64 KiB."));
    }
    if toml.contains('\0') {
        return Err(bad("service.toml holds a zero byte."));
    }
    let doc = toml_parser::parse(toml).map_err(|why| bad(&format!("service.toml cannot be parsed: {why}")))?;
    let mut map = Map::new();
    for (key, item) in doc.as_table() {
        let value = match item {
            Item::Value(TomlValue::InlineTable(_)) => return Err(bad("Inline tables are not allowed in service.toml.")),
            Item::Value(value) => toml_value_to_json(value)?,
            Item::Table(_) | Item::ArrayOfTables(_) => return Err(bad("Sections are not allowed in service.toml.")),
            Item::None => continue,
        };
        map.insert(key.to_owned(), value);
    }
    let raw: ServiceSpec = serde_json::from_value(Json::Object(map)).map_err(|why| bad(&why.to_string()))?;
    from_spec(raw)
}

/// Validates and normalizes an already-deserialized `ServiceSpec` (for example from a plugin's `[[services]]`).
pub fn from_spec(raw: ServiceSpec) -> Result<ParsedSpec, Refusal> {
    raw.check().map_err(bad)?;
    let health_port = match &raw.health {
        None => None,
        Some(health) => {
            let port_str = health.strip_prefix("tcp:").ok_or_else(|| bad("`health` is `tcp:` and one of `ports`."))?;
            if port_str.is_empty() || port_str.starts_with('0') || !port_str.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad("`health` is `tcp:` and one of `ports`."));
            }
            let port: u16 = port_str.parse().map_err(|_| bad("`health` is `tcp:` and one of `ports`."))?;
            Some(port)
        }
    };
    let command = match (&raw.argv, &raw.cmd) {
        (Some(argv), None) => CommandLine::Argv(argv.clone()),
        (None, Some(cmd)) => CommandLine::Cmd(cmd.clone()),
        _ => return Err(bad("Give `argv` or `cmd`, one of them.")),
    };
    let name = ServiceSpec::label(&raw.name);
    let description = raw.description.as_deref().map(ServiceSpec::label).filter(|line| !line.as_str().is_empty());
    let open = raw.open.as_deref().filter(|url| !url.is_empty()).map(Line::cleaned);
    let pass_env = raw.pass_env.clone().unwrap_or_default();
    let ports = raw.ports.clone().unwrap_or_default();
    let restart = raw.restart.unwrap_or(RestartPolicy::OnFailure);
    let start = raw.start.unwrap_or(StartPolicy::Deckhand);
    let cwd = raw.cwd.clone();
    Ok(ParsedSpec { raw, name, description, command, cwd, pass_env, ports, open, health_port, restart, start })
}

fn toml_value_to_json(value: &TomlValue) -> Result<Json, Refusal> {
    match value {
        TomlValue::String(text) => Ok(Json::String(text.value().clone())),
        TomlValue::Integer(n) => Ok(Json::Number((*n.value()).into())),
        TomlValue::Float(n) => Number::from_f64(*n.value()).map(Json::Number).ok_or_else(|| bad("A number in service.toml is not finite.")),
        TomlValue::Boolean(is) => Ok(Json::Bool(*is.value())),
        TomlValue::Datetime(at) => Ok(Json::String(at.value().to_string())),
        TomlValue::Array(items) => items.iter().map(toml_value_to_json).collect::<Result<Vec<_>, _>>().map(Json::Array),
        TomlValue::InlineTable(_) => Err(bad("Inline tables are not allowed in service.toml.")),
    }
}

/// Best-effort extraction of top-level `ports` from a `service.toml` that may contain unknown keys from a newer core.
/// Returns `Err(())` if the TOML itself cannot be parsed or `ports` has a shape this version does not understand.
pub(crate) fn extract_ports_from_toml(toml: &str) -> Result<Vec<u16>, ()> {
    let doc = toml_parser::parse(toml).map_err(|_| ())?;
    let Some(item) = doc.get("ports") else {
        return Ok(Vec::new());
    };
    let Item::Value(TomlValue::Array(arr)) = item else {
        return Err(());
    };
    let mut ports = Vec::with_capacity(arr.len());
    for entry in arr {
        let TomlValue::Integer(n) = entry else {
            return Err(());
        };
        let port = u16::try_from(*n.value()).map_err(|_| ())?;
        if port == 0 {
            return Err(());
        }
        ports.push(port);
    }
    Ok(ports)
}

// ---- slugs, ids and paths

/// A valid service folder name: 1..=40 bytes of `a-z`, `0-9`, `-` and `_`, starting with a letter or digit.
pub fn slug_ok(slug: &str) -> bool {
    (1..=SLUG_BYTES_MAX).contains(&slug.len()) && slug.bytes().enumerate().all(|(i, b)| b.is_ascii_lowercase() || b.is_ascii_digit() || (i > 0 && matches!(b, b'-' | b'_')))
}

/// Derives a safe folder slug from a service's display name (`"service"` when no ASCII letter or digit remains).
pub fn slug_of(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for byte in name.bytes() {
        let lower = byte.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            if dash && !out.is_empty() {
                if out.len() + 1 >= SLUG_BASE_MAX {
                    break;
                }
                out.push('-');
            }
            dash = false;
            out.push(lower as char);
            if out.len() >= SLUG_BASE_MAX {
                break;
            }
        } else {
            dash = true;
        }
    }
    if out.is_empty() { "service".into() } else { out }
}

/// Builds a user service id (`u/<slug>`).
pub fn user_id(slug: &str) -> Option<ServiceId> {
    slug_ok(slug).then(|| ServiceId::named(&format!("u/{slug}")).ok()).flatten()
}

/// Builds a plugin service id (`p/<plugin>/<slug>`).
pub fn plugin_id(plugin: &PluginId, slug: &str) -> Option<ServiceId> {
    (plugin.machine.is_none() && slug_ok(slug)).then(|| ServiceId::named(&format!("p/{}/{slug}", plugin.local.as_str())).ok()).flatten()
}

/// Splits a local service id into its owner and slug. Rejects remote, malformed, or legacy ids.
pub fn parse_id(id: &ServiceId) -> Option<(Owner, String)> {
    if id.machine.is_some() {
        return None;
    }
    let local = id.local.as_str();
    if let Some(slug) = local.strip_prefix("u/") {
        return slug_ok(slug).then(|| (Owner::User, slug.to_owned()));
    }
    if let Some(rest) = local.strip_prefix("p/") {
        let (plugin_part, slug) = rest.split_once('/')?;
        if slug.contains('/') || !slug_ok(slug) {
            return None;
        }
        let plugin = PluginId::named(plugin_part).ok()?;
        return Some((Owner::Plugin { plugin }, slug.to_owned()));
    }
    None
}

pub fn services_dir(data: &Place) -> Place {
    data.inside("services").expect("short folder name")
}

pub fn service_dir(data: &Place, slug: &str) -> Option<Place> {
    slug_ok(slug).then(|| services_dir(data).inside(slug)).flatten()
}

pub fn spec_path(data: &Place, slug: &str) -> Option<Place> {
    service_dir(data, slug)?.inside("service.toml")
}

/// Where S2 holds the run lock (`<data>/services/<slug>/run.lock`).
pub fn lock_path(data: &Place, slug: &str) -> Option<Place> {
    service_dir(data, slug)?.inside("run.lock")
}

/// Where S2/S3 keep the live log (`<data>/services/<slug>/logs/current.log`).
pub fn log_path(data: &Place, slug: &str) -> Option<Place> {
    service_dir(data, slug)?.inside("logs/current.log")
}

// ---- working folder and program resolution

/// Resolves a spec's `cwd`: empty or `~` is `home`, absolute stays absolute, `~/...` is under `home`,
/// and relative paths resolve under `base` (`home` for user services, package folder for plugin services).
pub fn resolve_cwd(base: &Place, home: &Place, cwd: Option<&str>) -> Result<Place, Refusal> {
    let Some(raw) = cwd else { return Ok(home.clone()) };
    if raw.is_empty() || raw == "~" {
        return Ok(home.clone());
    }
    if raw.len() > 4096 || raw.contains(['\0', '\r', '\n']) {
        return Err(bad("`cwd` isn't a valid path."));
    }
    if raw.split('/').any(|part| part == "..") {
        return Err(bad("`cwd` can't have `..` in it."));
    }
    if raw.starts_with('/') {
        return Place::new(raw).map_err(|_| bad("`cwd` isn't a valid path."));
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home.inside(rest).ok_or_else(|| bad("`cwd` isn't a valid path."));
    }
    base.inside(raw).ok_or_else(|| bad("`cwd` isn't a valid path."))
}

/// Candidate executable paths to check on disk when approving a service.
///
/// Bare names in `argv[0]` are looked up only in **absolute** entries of `PATH` (relative entries like `.` or `bin`
/// would depend on the core's working folder and are skipped). `cmd` resolves the user's login shell.
pub fn program_candidates(command: &CommandLine, path_env: Option<&str>, shell_env: Option<&str>) -> Result<Vec<Place>, Refusal> {
    match command {
        CommandLine::Cmd(_) => {
            if let Some(shell) = shell_env.filter(|s| !s.is_empty()) {
                let place = Place::new(shell).map_err(|_| bad("The login shell path in SHELL is not an absolute path."))?;
                return Ok(vec![place]);
            }
            Ok(vec![Place::new("/bin/zsh").expect("abs"), Place::new("/bin/sh").expect("abs")])
        }
        CommandLine::Argv(argv) => {
            let first = argv.first().filter(|s| !s.is_empty()).ok_or_else(|| bad("`argv` is empty."))?;
            if first.starts_with('/') {
                let place = Place::new(first).map_err(|_| bad("`argv[0]` is not a valid path."))?;
                return Ok(vec![place]);
            }
            if first.contains('/') {
                return Err(bad("`argv[0]` must be a program name or an absolute path."));
            }
            let Some(path) = path_env else {
                return Err(launch::not_now("Deckhand doesn't know the environment of your shell yet."));
            };
            let mut out = Vec::new();
            let mut seen = BTreeSet::new();
            for entry in path.split(':') {
                // Only absolute PATH folders are trusted: empty segments and relative folders depend on cwd.
                if !entry.starts_with('/') {
                    continue;
                }
                if let Some(candidate) = Place::new(entry).ok().and_then(|dir| dir.inside(first))
                    && seen.insert(candidate.clone())
                {
                    out.push(candidate);
                }
            }
            Ok(out)
        }
    }
}

/// Checks candidates in order via `Outside::files()`, returning the first executable regular file.
pub fn resolve_on_disk(files: &mut dyn Files, candidates: &[Place]) -> Result<Option<Place>, Refusal> {
    for candidate in candidates {
        match files.at(candidate, Last::Followed) {
            Ok(Found { is: Some(thing), .. }) if thing.kind == Kind::File && thing.mode & 0o111 != 0 => return Ok(Some(candidate.clone())),
            Ok(_) => {}
            Err(why) if matches!(why.code(), ErrorCode::NotFound | ErrorCode::WrongKind | ErrorCode::NoAccess) => {}
            Err(why) => return Err(why),
        }
    }
    Ok(None)
}

/// Whether a shell binary accepts POSIX `-l -c <cmd> sh` invocation.
pub fn shell_is_posix(shell: &Place) -> bool {
    let base = shell.name().trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-'));
    !NON_POSIX_SHELLS.contains(&base)
}

/// Builds the executable and argument vector for S2's `launch::Spec`.
pub fn launch_argv(command: &CommandLine, approved_program: &Place) -> (Place, Vec<String>) {
    match command {
        CommandLine::Argv(argv) => (approved_program.clone(), argv.iter().skip(1).cloned().collect()),
        CommandLine::Cmd(cmd) => {
            if shell_is_posix(approved_program) {
                (approved_program.clone(), vec!["-l".into(), "-c".into(), cmd.clone(), "sh".into()])
            } else {
                (Place::new("/bin/sh").expect("abs"), vec!["-c".into(), cmd.clone(), "sh".into()])
            }
        }
    }
}

/// Builds the minimal service environment (`For::Nobody` + approved `pass_env`) for S2's `launch::Spec`.
pub fn launch_env(spec: &ParsedSpec, path_env: Option<&str>) -> launch::Env {
    launch::Env { is_for: launch::For::Nobody { path: path_env.map(String::from), passes: spec.pass_env.clone() }, sets: BTreeMap::new() }
}

// ---- ports

/// Finds the first port in `ports` already declared by another service (stopped services included).
pub fn port_conflict<'a>(ports: &[u16], others: impl IntoIterator<Item = (ServiceId, Line, &'a [u16])>) -> Option<PortConflict> {
    let others: Vec<_> = others.into_iter().collect();
    for &port in ports {
        for (owner, owner_name, their_ports) in &others {
            if their_ports.contains(&port) {
                return Some(PortConflict { port, owner: owner.clone(), owner_name: owner_name.clone() });
            }
        }
    }
    None
}

/// Formats a user-facing note when an external program occupies a declared port (reported, never reclaimed).
pub fn port_busy_note(port: u16, owner: Option<&ExternalPortOwner>, secrets: &Secrets) -> Words {
    let text = match owner {
        Some(ExternalPortOwner { pid, name: Some(name) }) => {
            let clean = secrets.cut_line(name, 80);
            if clean.as_str().is_empty() { format!("Port {port} is in use by pid {pid}.") } else { format!("Port {port} is in use by {}, pid {pid}.", clean.as_str()) }
        }
        Some(ExternalPortOwner { pid, name: None }) => format!("Port {port} is in use by pid {pid}."),
        None => format!("Port {port} is in use by another program."),
    };
    Words::new(&secrets.hide(&text))
}

// ---- safe non-blocking spec file I/O (workers only)

/// Reads `<data>/services/<slug>/service.toml` without following symlinks on any managed component or the file itself.
pub fn read_spec_file(files: &mut dyn Files, data: &Place, slug: &str) -> SpecRead {
    let Some(dir) = service_dir(data, slug) else {
        return SpecRead::Refused(Words::new("Invalid service slug."));
    };
    let root = services_dir(data);
    match files.at(&root, Last::Itself) {
        Ok(Found { is: None, .. }) => return SpecRead::Missing,
        Ok(Found { is: Some(thing), .. }) if thing.kind == Kind::Folder => {}
        Ok(_) => return SpecRead::Refused(Words::new("The services folder is not a real folder.")),
        Err(why) => return SpecRead::Refused(Words::new(why.message())),
    }
    let dir_real = match files.at(&dir, Last::Itself) {
        Ok(Found { is: None, .. }) => return SpecRead::Missing,
        Ok(Found { real, is: Some(thing) }) if thing.kind == Kind::Folder => real,
        Ok(_) => return SpecRead::Refused(Words::new("The service folder is not a real folder.")),
        Err(why) => return SpecRead::Refused(Words::new(why.message())),
    };
    let Some(path) = dir_real.inside("service.toml") else {
        return SpecRead::Refused(Words::new("Invalid service.toml path."));
    };
    match files.at(&path, Last::Itself) {
        Ok(Found { is: None, .. }) => return SpecRead::Missing,
        Ok(Found { is: Some(thing), .. }) if thing.kind == Kind::File => {}
        Ok(Found { is: Some(thing), .. }) if thing.kind == Kind::Link => {
            return SpecRead::Refused(Words::new("service.toml is a symbolic link and cannot be read."));
        }
        Ok(_) => return SpecRead::Refused(Words::new("service.toml is not a regular file.")),
        Err(why) => return SpecRead::Refused(Words::new(why.message())),
    }
    if files.is_secret(&path) {
        return SpecRead::Refused(Words::new("Refused to read a credential file as service.toml."));
    }
    let read = match files.read_to_remember(&path, Some(&dir_real), SERVICE_TOML_BYTES_MAX) {
        Ok(read) => read,
        Err(why) => return SpecRead::Refused(Words::new(why.message())),
    };
    let Ok(text) = std::str::from_utf8(&read.bytes) else {
        return SpecRead::Refused(Words::new("service.toml is not valid UTF-8."));
    };
    if text.contains('\0') {
        return SpecRead::Refused(Words::new("service.toml holds a zero byte."));
    }
    SpecRead::Ok(text.into())
}

/// Captures the immutable on-disk baseline for `<data>/services/<slug>/service.toml` without following symlinks.
pub fn capture_spec_image(files: &mut dyn Files, data: &Place, slug: &str) -> Result<Image, Refusal> {
    let Some(dir) = service_dir(data, slug) else {
        return Err(bad("Invalid service slug."));
    };
    let root = services_dir(data);
    match files.at(&root, Last::Itself)? {
        Found { is: None, .. } => return Ok(Image::Nothing),
        Found { is: Some(thing), .. } if thing.kind == Kind::Folder => {}
        Found { is: Some(thing), .. } if thing.kind == Kind::Link => {
            return Err(Refusal::new(ErrorCode::WrongKind, "services is a symbolic link, not a folder."));
        }
        Found { is: Some(_), .. } => return Err(Refusal::new(ErrorCode::WrongKind, "services is not a folder.")),
    }
    let dir_real = match files.at(&dir, Last::Itself)? {
        Found { is: None, .. } => return Ok(Image::Nothing),
        Found { real, is: Some(thing) } if thing.kind == Kind::Folder => real,
        Found { is: Some(thing), .. } if thing.kind == Kind::Link => {
            return Err(Refusal::new(ErrorCode::WrongKind, format!("{slug} is a symbolic link, not a folder.")));
        }
        Found { is: Some(_), .. } => return Err(Refusal::new(ErrorCode::WrongKind, format!("{slug} is not a folder."))),
    };
    let path = dir_real.inside("service.toml").expect("short file name");
    match files.at(&path, Last::Itself)? {
        Found { is: None, .. } => Ok(Image::Nothing),
        Found { is: Some(thing), .. } if thing.kind == Kind::File => {
            if files.is_secret(&path) {
                return Err(Refusal::new(ErrorCode::CredentialsFile, "Refused to write a credential file."));
            }
            let current = files.read_to_remember(&path, Some(&dir_real), DOC_BYTES_MAX as usize)?;
            let hash = Sha256(sha2::Sha256::digest(&current.bytes).into());
            Ok(Image::File { is: current.is.is, hash })
        }
        Found { is: Some(thing), .. } if thing.kind == Kind::Link => Err(Refusal::new(ErrorCode::WrongKind, "service.toml is a symbolic link and cannot be overwritten.")),
        Found { is: Some(_), .. } => Err(Refusal::new(ErrorCode::WrongKind, "service.toml is not a regular file.")),
    }
}

/// Writes `<data>/services/<slug>/service.toml` atomically with `0o600` permissions inside `0o700` private directories,
/// replacing only the captured `expected` disk image and never chmodding an existing inode or following symlinks.
pub fn write_spec_file(files: &mut dyn Files, data: &Place, slug: &str, toml: &[u8], expected: &Image) -> Result<(), Refusal> {
    if !slug_ok(slug) {
        return Err(bad("Invalid service slug."));
    }
    if toml.is_empty() || toml.len() > SERVICE_TOML_BYTES_MAX || toml.contains(&0) {
        return Err(bad("Invalid service.toml bytes."));
    }
    let root = services_dir(data);
    folders_above(files, &root).1.map_err(not_done_refusal)?;
    ensure_private_dir(files, &root)?;
    let (dir_real, dir_id) = ensure_private_dir(files, &service_dir(data, slug).expect("valid slug"))?;
    let path = dir_real.inside("service.toml").expect("short file name");
    if files.is_secret(&path) {
        return Err(Refusal::new(ErrorCode::CredentialsFile, "Refused to write a credential file."));
    }
    let (instead_of, over) = match expected {
        Image::Nothing => (OnDisk::Nothing(DiskHasNothing {}), None),
        Image::File { is, hash } => (OnDisk::File(DiskHas { hash: *hash }), Some(is)),
    };
    let save = Save { to: path, text: Arc::from(toml), instead_of, within: Some(dir_id) };
    match files.save_private(over, &save) {
        Saved::Saved(_) | Saved::NotKept(..) => Ok(()),
        Saved::Untouched(Why::Changed) | Saved::KeptBeside(..) => Err(Refusal::new(ErrorCode::Stale, "service.toml changed while saving. Try again.")),
        Saved::Untouched(Why::Failed(err)) if err.kind() == std::io::ErrorKind::StorageFull => Err(Refusal::new(ErrorCode::DiskFull, "The disk is full.")),
        Saved::Untouched(Why::ReadOnly) => Err(Refusal::new(ErrorCode::NoAccess, "service.toml is read-only.")),
        Saved::Untouched(why) => Err(Refusal::new(ErrorCode::NoAccess, format!("service.toml could not be saved: {why:?}."))),
    }
}

fn ensure_private_dir(files: &mut dyn Files, dir: &Place) -> Result<(Place, Id), Refusal> {
    match files.at(dir, Last::Itself)? {
        Found { real, is: Some(thing) } if thing.kind == Kind::Folder => {
            let id = thing.id;
            if thing.mode & 0o777 != 0o700 {
                files.set_mode(&FileItem { at: real.clone(), is: thing }, 0o700).map_err(not_done_refusal)?;
            }
            Ok((real, id))
        }
        Found { is: Some(thing), .. } if thing.kind == Kind::Link => Err(Refusal::new(ErrorCode::WrongKind, format!("{} is a symbolic link, not a folder.", dir.name()))),
        Found { is: Some(_), .. } => Err(Refusal::new(ErrorCode::WrongKind, format!("{} is not a folder.", dir.name()))),
        Found { is: None, .. } => {
            let made = files.make(dir, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).map_err(not_done_refusal)?;
            if made.is.mode & 0o777 != 0o700 {
                files.set_mode(&made, 0o700).map_err(not_done_refusal)?;
            }
            Ok((made.at, made.is.id))
        }
    }
}

fn not_done_refusal(not: NotDone) -> Refusal {
    match not.why {
        Hitch::Full => Refusal::new(ErrorCode::DiskFull, "The disk is full."),
        Hitch::Changed | Hitch::Taken => Refusal::new(ErrorCode::Stale, "The service folder changed while saving. Try again."),
        Hitch::NoAccess => Refusal::new(ErrorCode::NoAccess, "Permission denied while writing service.toml."),
        Hitch::Refused => Refusal::new(ErrorCode::WrongKind, "A link or unexpected file stands where service.toml belongs."),
        other => Refusal::new(ErrorCode::NotNow, format!("service.toml could not be written: {other:?}.")),
    }
}

// ---- secret redaction

/// Env secrets from a service's `pass_env` (each value whole and each line of it >= 4 bytes), plus pattern secrets.
/// Always applied **before** cutting, matching, or storing any derived text.
#[derive(Default, Clone)]
pub struct Secrets(BTreeSet<String>);

impl Secrets {
    pub fn new<'a>(values: impl IntoIterator<Item = &'a str>) -> Self {
        let lines = |value: &'a str| std::iter::once(value).chain(value.split(['\r', '\n'])).map(as_seen);
        let parts = values.into_iter().flat_map(lines).flat_map(|line| [line.trim().to_owned(), line]);
        Self(parts.filter(|part| part.len() >= SECRET_BYTES_MIN && !part.trim().is_empty()).collect())
    }

    /// Builds the secret set for a service from the values currently in the user's environment for its `pass_env`.
    pub fn from_pass_env(model: &Model, pass_env: &[String]) -> Self {
        Self::new(pass_env.iter().filter_map(|name| launch::users_have(model, name)))
    }

    /// Redacts env secrets (including overlapping occurrences) and pattern secrets from the full text.
    /// Call this before cutting, matching, or storing.
    pub fn hide(&self, text: &str) -> String {
        let text = as_seen(text);
        secrets::hidden_with_parts(&text, self.0.iter().flat_map(|secret| places(&text, secret)))
    }

    /// Redacts first, then collapses to a single clean line.
    pub fn line(&self, text: &str) -> Line {
        Line::cleaned(&self.hide(text))
    }

    /// Redacts the whole text first, then cuts cleanly at `max_bytes` on a UTF-8 boundary.
    pub fn cut_line(&self, text: &str, max_bytes: usize) -> Line {
        let redacted = Line::cleaned(&self.hide(text));
        let s = redacted.as_str();
        if s.len() <= max_bytes {
            return redacted;
        }
        let mut end = max_bytes;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        Line::cleaned(&s[..end])
    }
}

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secrets({})", self.0.len())
    }
}

fn places<'a>(text: &'a str, secret: &'a str) -> impl Iterator<Item = Range<usize>> {
    let first = secret.chars().next().map_or(1, char::len_utf8);
    let mut from = 0;
    std::iter::from_fn(move || {
        let at = from + text[from..].find(secret)?;
        from = at + first;
        Some(at..at + secret.len())
    })
}

fn as_seen(text: &str) -> String {
    secrets::plain(text).chars().filter(|c| c.is_control() || !unseen(*c)).collect()
}

fn bad(why: &str) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, why)
}
