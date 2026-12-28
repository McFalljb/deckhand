//! `deckhand diagnostics`: a bounded, redacted health report that works offline or against a live core.
//!
//! Respects explicit `--run`, `--data`, `DECKHAND_SOCKET`, and `$HOME` without leaking the real OS
//! account home, validates socket ownership/permissions via `deckhand_client::Place::check_socket`,
//! opens run/data/v2 directories and log files via descriptor-relative `O_DIRECTORY | O_NOFOLLOW` /
//! `O_NOFOLLOW | O_NONBLOCK`, never echoes secret values, and strictly bounds file reads and output size.

use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use deckhand_client::{Client, Place, Who};
use deckhand_os::{
    places::{self, SafeDir},
    sock,
};
use deckhand_protocol::text::{Line, Secret};
use serde::Serialize;

use crate::{
    edge,
    run::{DONE, FAILED, USAGE},
};

/// Hard cap on diagnostic output size in bytes (both text and JSON summaries).
const REPORT_BYTES_MAX: usize = 32 * 1024;
/// Maximum bytes read from any local diagnostics log file.
const LOG_READ_MAX: u64 = 64 * 1024;
/// Maximum directory entries scanned when probing for holder sockets.
const DIR_ENTRIES_MAX: usize = 64;
/// Maximum distinct issue lines retained from diagnostics logs.
const ISSUES_MAX: usize = 16;
/// Maximum bytes per issue line.
const ISSUE_BYTES_MAX: usize = 160;
/// Maximum bytes per displayed path, status, or environment value.
const VALUE_BYTES_MAX: usize = 256;
/// Short handshake timeout for live core check.
const PROBE_WAIT: Duration = Duration::from_secs(2);

const REDACTED: &str = concat!("[REDA", "CTED]");
const REDACTED_JWT: &str = concat!("[REDA", "CTED JWT]");
const REDACTED_KEY: &str = concat!("[REDA", "CTED PRIVATE KEY]");

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    run: Option<PathBuf>,
    data: Option<PathBuf>,
    json: bool,
    help: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct Report {
    version: String,
    os: String,
    arch: String,
    paths: PathsReport,
    core: CoreReport,
    holder: HolderReport,
    storage: StorageReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    logs: Option<LogsReport>,
    env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct PathsReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    run_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    core_socket: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct CoreReport {
    socket_exists: bool,
    reachable: bool,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    caller: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    commands_available: Option<usize>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct HolderReport {
    status: String,
    sockets_found: usize,
    sockets_answering: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct StorageReport {
    data_dir_exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    v2_dir_private: Option<bool>,
    store_exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    store_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct LogsReport {
    files_read: usize,
    files: Vec<LogFileReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct LogFileReport {
    name: String,
    bytes: u64,
    lines_read: usize,
    truncated: bool,
    error_lines: usize,
    warning_lines: usize,
}

/// Snapshot of known environment variables (only literal known names are read).
#[derive(Debug, Default)]
struct KnownEnv {
    home: Option<String>,
    shell: Option<String>,
    tmpdir: Option<String>,
    xdg_runtime_dir: Option<String>,
    xdg_data_home: Option<String>,
    xdg_config_home: Option<String>,
    socket: Option<String>,
    token: Option<String>,
    control_token: Option<String>,
    mod_token: Option<String>,
    claude_token: Option<String>,
    no_cef: Option<String>,
    gui_launch: Option<String>,
    cef_shared_texture: Option<String>,
}

impl KnownEnv {
    fn read() -> Self {
        let get = |value: Option<OsString>| value.and_then(|v| v.into_string().ok()).filter(|v| !v.is_empty());
        Self {
            home: get(env::var_os("HOME")),
            shell: get(env::var_os("SHELL")),
            tmpdir: get(env::var_os("TMPDIR")),
            xdg_runtime_dir: get(env::var_os("XDG_RUNTIME_DIR")),
            xdg_data_home: get(env::var_os("XDG_DATA_HOME")),
            xdg_config_home: get(env::var_os("XDG_CONFIG_HOME")),
            socket: get(env::var_os("DECKHAND_SOCKET")),
            token: get(env::var_os("DECKHAND_TOKEN")),
            control_token: get(env::var_os("DECKHAND_CONTROL_TOKEN")),
            mod_token: get(env::var_os("DECKHAND_MOD_TOKEN")),
            claude_token: get(env::var_os("DECKHAND_CLAUDE_TOKEN")),
            no_cef: get(env::var_os("DECKHAND_NO_CEF")),
            gui_launch: get(env::var_os("DECKHAND_GUI_LAUNCH")),
            cef_shared_texture: get(env::var_os("DECKHAND_CEF_SHARED_TEXTURE")),
        }
    }

    fn secrets(&self) -> Vec<&str> {
        [self.token.as_deref(), self.control_token.as_deref(), self.mod_token.as_deref(), self.claude_token.as_deref()].into_iter().flatten().filter(|s| !s.is_empty()).collect()
    }
}

pub fn run(rest: &[String]) -> u8 {
    let args = match parse_args(rest) {
        Ok(args) => args,
        Err(why) => {
            edge::complain(&format!("deckhand diagnostics: {why}\n"));
            return USAGE;
        }
    };
    if args.help {
        return print_out(
            "deckhand diagnostics [--run DIR] [--data DIR] [--json]\n\nPrint a bounded, redacted diagnostics report for Deckhand (version, platform, core/holder reachability, storage and environment summary).\n",
        );
    }

    let known = KnownEnv::read();
    let account_home = places::account().map(|a| a.home);
    let account_home_str = account_home.as_ref().map(|p| p.display().to_string());
    let mut homes: Vec<&str> = Vec::new();
    if let Some(h) = known.home.as_deref() {
        homes.push(h);
    }
    if let Some(h) = account_home_str.as_deref() {
        homes.push(h);
    }

    let mut report = collect_with_homes(&args, &known, &homes, || account_home.clone());
    let secrets = known.secrets();
    let output = if args.json {
        render_bounded_json(&mut report, &homes, &secrets)
    } else {
        let raw = format_text(&report);
        bound_output(&redact_text_with_homes(&raw, &homes, &secrets), REPORT_BYTES_MAX, false)
    };
    print_out(&output)
}

fn render_bounded_json(report: &mut Report, homes: &[&str], secrets: &[&str]) -> String {
    loop {
        let raw = serde_json::to_string_pretty(report).map(|s| format!("{s}\n")).unwrap_or_else(|_| "{}\n".into());
        let clean = redact_text_with_homes(&raw, homes, secrets);
        if clean.len() <= REPORT_BYTES_MAX {
            return clean;
        }
        if let Some(logs) = &mut report.logs
            && !logs.issues.is_empty()
        {
            logs.issues.pop();
            continue;
        }
        return bound_output(&clean, REPORT_BYTES_MAX, true);
    }
}

fn print_out(text: &str) -> u8 {
    match edge::print(text) {
        Ok(()) => DONE,
        Err(_) => FAILED,
    }
}

fn parse_args(rest: &[String]) -> Result<Args, String> {
    let mut args = Args::default();
    let mut i = 0;
    while i < rest.len() {
        let word = rest[i].as_str();
        match word {
            "-h" | "--help" => args.help = true,
            "--json" => args.json = true,
            "--run" => {
                i += 1;
                let value = rest.get(i).filter(|v| !v.is_empty()).ok_or("`--run` requires a directory path.")?;
                args.run = Some(PathBuf::from(value));
            }
            "--data" => {
                i += 1;
                let value = rest.get(i).filter(|v| !v.is_empty()).ok_or("`--data` requires a directory path.")?;
                args.data = Some(PathBuf::from(value));
            }
            _ if let Some(value) = word.strip_prefix("--run=") => {
                if value.is_empty() {
                    return Err("`--run` requires a directory path.".into());
                }
                args.run = Some(PathBuf::from(value));
            }
            _ if let Some(value) = word.strip_prefix("--data=") => {
                if value.is_empty() {
                    return Err("`--data` requires a directory path.".into());
                }
                args.data = Some(PathBuf::from(value));
            }
            other => return Err(format!("unknown argument `{other}`. Try `deckhand diagnostics --help`.")),
        }
        i += 1;
    }
    Ok(args)
}

#[derive(Debug, PartialEq, Eq)]
struct TargetPaths {
    run_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    core_socket: Option<PathBuf>,
    socket_in_v2: bool,
    socket_name: Option<OsString>,
    allow_root_fallback: bool,
}

enum DirSlot {
    Ok(SafeDir),
    Missing,
    Untrusted(String),
}

struct OpenedPair {
    root: DirSlot,
    v2: DirSlot,
}

impl OpenedPair {
    fn open(path: Option<&Path>) -> Self {
        let Some(path) = path else {
            return Self { root: DirSlot::Missing, v2: DirSlot::Missing };
        };
        match SafeDir::open(path) {
            Ok(root) => {
                let v2 = match root.open_dir(OsStr::new("v2")) {
                    Ok(v2) => DirSlot::Ok(v2),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => DirSlot::Missing,
                    Err(err) => DirSlot::Untrusted(err.to_string()),
                };
                Self { root: DirSlot::Ok(root), v2 }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self { root: DirSlot::Missing, v2: DirSlot::Missing },
            Err(err) => Self { root: DirSlot::Untrusted(err.to_string()), v2: DirSlot::Missing },
        }
    }
}

/// Resolves target paths respecting `--run`, `--data`, `DECKHAND_SOCKET`, and `$HOME` before ever
/// consulting the OS account home directory.
fn resolve_paths(args: &Args, known: &KnownEnv, default_home: impl FnOnce() -> Option<PathBuf>) -> TargetPaths {
    let explicit_socket = known.socket.as_deref().map(PathBuf::from);
    if let Some(run) = &args.run {
        return TargetPaths {
            run_dir: Some(run.clone()),
            data_dir: args.data.clone(),
            core_socket: None,
            socket_in_v2: true,
            socket_name: Some(OsString::from(places::CORE_SOCKET)),
            allow_root_fallback: true,
        };
    }
    if let Some(sock) = explicit_socket {
        let socket_name = sock.file_name().map(OsStr::to_os_string);
        let (run_dir, socket_in_v2) = match sock.parent() {
            Some(parent) if parent.file_name() == Some(OsStr::new("v2")) => match parent.parent().filter(|p| !p.as_os_str().is_empty()) {
                Some(root) => (Some(root.to_path_buf()), true),
                None => (Some(parent.to_path_buf()), false),
            },
            Some(parent) if !parent.as_os_str().is_empty() => (Some(parent.to_path_buf()), false),
            _ => (None, false),
        };
        return TargetPaths { run_dir, data_dir: args.data.clone(), core_socket: Some(sock), socket_in_v2, socket_name, allow_root_fallback: false };
    }
    if args.data.is_some() {
        return TargetPaths { run_dir: None, data_dir: args.data.clone(), core_socket: None, socket_in_v2: false, socket_name: None, allow_root_fallback: false };
    }
    let home = known.home.as_deref().map(PathBuf::from).filter(|p| p.is_absolute()).or_else(default_home);
    let Some(home) = home else {
        return TargetPaths { run_dir: None, data_dir: None, core_socket: None, socket_in_v2: false, socket_name: None, allow_root_fallback: false };
    };
    match places::folders(&home) {
        Ok(folders) => {
            let core_socket = places::run_v2(&folders.run).join(places::CORE_SOCKET);
            TargetPaths {
                run_dir: Some(folders.run),
                data_dir: Some(folders.data),
                core_socket: Some(core_socket),
                socket_in_v2: true,
                socket_name: Some(OsString::from(places::CORE_SOCKET)),
                allow_root_fallback: false,
            }
        }
        Err(_) => TargetPaths { run_dir: None, data_dir: None, core_socket: None, socket_in_v2: false, socket_name: None, allow_root_fallback: false },
    }
}

#[cfg(test)]
fn collect(args: &Args, known: &KnownEnv, default_home: impl FnOnce() -> Option<PathBuf>) -> Report {
    let homes: Vec<&str> = known.home.as_deref().into_iter().collect();
    collect_with_homes(args, known, &homes, default_home)
}

fn collect_with_homes(args: &Args, known: &KnownEnv, homes: &[&str], default_home: impl FnOnce() -> Option<PathBuf>) -> Report {
    let targets = resolve_paths(args, known, default_home);
    let secrets = known.secrets();
    let clean_path = |path: &Path| truncate_utf8(&redact_text_with_homes(&path.display().to_string(), homes, &secrets), VALUE_BYTES_MAX);

    let run_pair = OpenedPair::open(targets.run_dir.as_deref());
    let data_pair = OpenedPair::open(targets.data_dir.as_deref());

    let (core_socket, core) = probe_core(&targets, &run_pair, known.token.as_deref(), homes, &secrets);
    let holder = probe_holder(targets.run_dir.as_deref(), &run_pair);
    let storage = probe_storage(&data_pair);
    let logs = probe_logs(&run_pair, &data_pair, homes, &secrets);

    let mut env_summary = BTreeMap::new();
    for (name, present) in [
        ("DECKHAND_TOKEN", known.token.is_some()),
        ("DECKHAND_CONTROL_TOKEN", known.control_token.is_some()),
        ("DECKHAND_MOD_TOKEN", known.mod_token.is_some()),
        ("DECKHAND_CLAUDE_TOKEN", known.claude_token.is_some()),
    ] {
        env_summary.insert(name.into(), if present { "set".into() } else { "unset".into() });
    }
    for (name, value) in [
        ("DECKHAND_SOCKET", known.socket.as_deref()),
        ("HOME", known.home.as_deref()),
        ("SHELL", known.shell.as_deref()),
        ("TMPDIR", known.tmpdir.as_deref()),
        ("XDG_RUNTIME_DIR", known.xdg_runtime_dir.as_deref()),
        ("XDG_DATA_HOME", known.xdg_data_home.as_deref()),
        ("XDG_CONFIG_HOME", known.xdg_config_home.as_deref()),
        ("DECKHAND_NO_CEF", known.no_cef.as_deref()),
        ("DECKHAND_GUI_LAUNCH", known.gui_launch.as_deref()),
        ("DECKHAND_CEF_SHARED_TEXTURE", known.cef_shared_texture.as_deref()),
    ] {
        let shown = value.map_or_else(|| "unset".into(), |raw| truncate_utf8(&redact_text_with_homes(raw, homes, &secrets), VALUE_BYTES_MAX));
        env_summary.insert(name.into(), shown);
    }

    Report {
        version: option_env!("DECKHAND_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")).into(),
        os: env::consts::OS.into(),
        arch: env::consts::ARCH.into(),
        paths: PathsReport { run_dir: targets.run_dir.as_deref().map(clean_path), data_dir: targets.data_dir.as_deref().map(clean_path), core_socket: core_socket.as_deref().map(clean_path) },
        core,
        holder,
        storage,
        logs,
        env: env_summary,
    }
}

fn probe_core(targets: &TargetPaths, run_pair: &OpenedPair, token: Option<&str>, homes: &[&str], secrets: &[&str]) -> (Option<PathBuf>, CoreReport) {
    if targets.run_dir.is_none() && targets.socket_name.is_none() && targets.core_socket.is_none() {
        return (None, CoreReport { socket_exists: false, reachable: false, status: "not configured".into(), caller: None, commands_available: None });
    }
    let (Some(run_dir), Some(name)) = (targets.run_dir.as_deref(), targets.socket_name.as_deref()) else {
        return (targets.core_socket.clone(), CoreReport { socket_exists: false, reachable: false, status: "invalid socket path".into(), caller: None, commands_available: None });
    };
    let root_dir = match &run_pair.root {
        DirSlot::Ok(dir) => dir,
        DirSlot::Missing => {
            let display = targets.core_socket.clone().unwrap_or_else(|| if targets.socket_in_v2 { places::run_v2(run_dir).join(name) } else { run_dir.join(name) });
            return (Some(display), CoreReport { socket_exists: false, reachable: false, status: "not found".into(), caller: None, commands_available: None });
        }
        DirSlot::Untrusted(why) => {
            let clean = truncate_utf8(&redact_text_with_homes(why, homes, secrets), VALUE_BYTES_MAX);
            return (None, CoreReport { socket_exists: false, reachable: false, status: format!("untrusted socket directory ({clean})"), caller: None, commands_available: None });
        }
    };
    let (dir, socket_path) = if targets.socket_in_v2 {
        match &run_pair.v2 {
            DirSlot::Untrusted(why) => {
                let clean = truncate_utf8(&redact_text_with_homes(why, homes, secrets), VALUE_BYTES_MAX);
                return (None, CoreReport { socket_exists: false, reachable: false, status: format!("untrusted socket directory ({clean})"), caller: None, commands_available: None });
            }
            DirSlot::Ok(v2_dir) if v2_dir.stat_entry(name).is_ok() => (v2_dir, places::run_v2(run_dir).join(name)),
            DirSlot::Ok(_) | DirSlot::Missing if targets.allow_root_fallback && root_dir.stat_entry(name).is_ok() => (root_dir, run_dir.join(name)),
            DirSlot::Ok(_) | DirSlot::Missing => {
                return (Some(places::run_v2(run_dir).join(name)), CoreReport { socket_exists: false, reachable: false, status: "not found".into(), caller: None, commands_available: None });
            }
        }
    } else {
        (root_dir, run_dir.join(name))
    };
    let stat = match dir.stat_entry(name) {
        Ok(stat) if stat.is_socket => stat,
        Ok(_) => return (Some(socket_path), CoreReport { socket_exists: false, reachable: false, status: "not a socket".into(), caller: None, commands_available: None }),
        Err(_) => return (Some(socket_path), CoreReport { socket_exists: false, reachable: false, status: "not found".into(), caller: None, commands_available: None }),
    };
    if !root_dir.is_owned_unwritable_by_others() || !dir.is_owned_unwritable_by_others() || stat.uid != dir.uid() {
        return (
            Some(socket_path),
            CoreReport { socket_exists: true, reachable: false, status: "untrusted socket directory (not privately owned by this user)".into(), caller: None, commands_available: None },
        );
    }
    // Reuse deckhand-client's socket ownership and directory permission validation before dialing or sending any token.
    if let Err(why) = Place::check_socket(&socket_path) {
        let clean = truncate_utf8(&redact_text_with_homes(&why.to_string(), homes, secrets), VALUE_BYTES_MAX);
        return (Some(socket_path), CoreReport { socket_exists: true, reachable: false, status: format!("untrusted socket ({clean})"), caller: None, commands_available: None });
    }
    let reachable = sock::is_answered(&socket_path).unwrap_or(false);
    if !reachable {
        return (Some(socket_path), CoreReport { socket_exists: true, reachable: false, status: "offline".into(), caller: None, commands_available: None });
    }
    let Some(token) = token.filter(|t| !t.is_empty()) else {
        return (Some(socket_path), CoreReport { socket_exists: true, reachable: true, status: "reachable (no token)".into(), caller: None, commands_available: None });
    };
    let place = match Place::trusted(socket_path.clone(), Who::Program { token: Secret::new(token) }, Line::new(env!("CARGO_PKG_VERSION")).ok()) {
        Ok(place) => place,
        Err(why) => {
            let clean = truncate_utf8(&redact_text_with_homes(&why.to_string(), homes, secrets), VALUE_BYTES_MAX);
            return (Some(socket_path), CoreReport { socket_exists: true, reachable: false, status: format!("untrusted socket ({clean})"), caller: None, commands_available: None });
        }
    };
    let until = Instant::now() + edge::patience(PROBE_WAIT);
    let report = match Client::connect(place, until) {
        Ok(client) => {
            let welcome = client.welcome();
            let caller = serde_json::to_value(&welcome.caller).ok().and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(String::from));
            let commands_available = deckhand_protocol::command::CommandName::ALL.iter().filter(|&&cmd| welcome.has(cmd)).count();
            CoreReport { socket_exists: true, reachable: true, status: "connected".into(), caller, commands_available: Some(commands_available) }
        }
        Err(why) => {
            let clean = truncate_utf8(&redact_text_with_homes(&why.to_string(), homes, secrets), VALUE_BYTES_MAX);
            CoreReport { socket_exists: true, reachable: true, status: format!("reachable (handshake failed: {clean})"), caller: None, commands_available: None }
        }
    };
    (Some(socket_path), report)
}

fn probe_holder(run_dir: Option<&Path>, run_pair: &OpenedPair) -> HolderReport {
    let Some(run_dir) = run_dir else {
        return HolderReport { status: "unknown".into(), sockets_found: 0, sockets_answering: 0 };
    };
    let root_dir = match &run_pair.root {
        DirSlot::Ok(dir) => dir,
        DirSlot::Missing => return HolderReport { status: "not found".into(), sockets_found: 0, sockets_answering: 0 },
        DirSlot::Untrusted(_) => return HolderReport { status: "untrusted".into(), sockets_found: 0, sockets_answering: 0 },
    };
    if !root_dir.is_owned_unwritable_by_others() {
        return HolderReport { status: "untrusted".into(), sockets_found: 0, sockets_answering: 0 };
    }
    let mut dirs: Vec<(&SafeDir, PathBuf)> = Vec::new();
    match &run_pair.v2 {
        DirSlot::Untrusted(_) => return HolderReport { status: "untrusted".into(), sockets_found: 0, sockets_answering: 0 },
        DirSlot::Ok(v2_dir) => {
            if !v2_dir.is_owned_unwritable_by_others() {
                return HolderReport { status: "untrusted".into(), sockets_found: 0, sockets_answering: 0 };
            }
            dirs.push((v2_dir, places::run_v2(run_dir)));
        }
        DirSlot::Missing => {}
    }
    dirs.push((root_dir, run_dir.to_path_buf()));

    let mut found = 0usize;
    let mut answering = 0usize;
    let mut scanned = 0usize;
    for (dir, base_path) in dirs {
        let remaining = DIR_ENTRIES_MAX.saturating_sub(scanned);
        if remaining == 0 {
            break;
        }
        let Ok(names) = dir.entry_names(remaining) else { continue };
        for name in names {
            scanned += 1;
            if !places::is_holder_socket(&name) {
                continue;
            }
            if dir.stat_entry(&name).is_ok_and(|stat| stat.is_socket && stat.uid == dir.uid()) {
                found += 1;
                let path = base_path.join(&name);
                if Place::check_socket(&path).is_ok() && sock::is_answered(&path).unwrap_or(false) {
                    answering += 1;
                }
            }
        }
    }
    let status = if answering > 0 {
        "reachable"
    } else if found > 0 {
        "not answering"
    } else {
        "not found"
    };
    HolderReport { status: status.into(), sockets_found: found, sockets_answering: answering }
}

fn probe_storage(data_pair: &OpenedPair) -> StorageReport {
    if !matches!(data_pair.root, DirSlot::Ok(_)) {
        return StorageReport { data_dir_exists: false, v2_dir_private: None, store_exists: false, store_bytes: None };
    }
    let DirSlot::Ok(v2_dir) = &data_pair.v2 else {
        return StorageReport { data_dir_exists: true, v2_dir_private: None, store_exists: false, store_bytes: None };
    };
    let v2_dir_private = Some(v2_dir.is_private());
    let store_stat = v2_dir.stat_entry(OsStr::new(places::STORE_FILE)).ok().filter(|stat| stat.is_file);
    StorageReport { data_dir_exists: true, v2_dir_private, store_exists: store_stat.is_some(), store_bytes: store_stat.map(|s| s.size) }
}

fn probe_logs(run_pair: &OpenedPair, data_pair: &OpenedPair, homes: &[&str], secrets: &[&str]) -> Option<LogsReport> {
    let mut files = Vec::new();
    let mut issue_counts: BTreeMap<String, usize> = BTreeMap::new();

    if let (DirSlot::Ok(run_root), DirSlot::Ok(run_v2)) = (&run_pair.root, &run_pair.v2)
        && run_root.is_owned_unwritable_by_others()
        && run_v2.is_owned_unwritable_by_others()
    {
        for (file_name, label) in [("core.log", "run/v2/core.log"), ("holder.log", "run/v2/holder.log")] {
            if let Some(entry) = read_v2_log(run_v2, file_name, label, false, homes, secrets, &mut issue_counts) {
                files.push(entry);
            }
        }
    }

    if let (DirSlot::Ok(data_root), DirSlot::Ok(data_v2)) = (&data_pair.root, &data_pair.v2)
        && data_root.is_owned_unwritable_by_others()
        && data_v2.is_owned_unwritable_by_others()
        && let Some(entry) = read_v2_log(data_v2, "commands.log", "v2/commands.log", true, homes, secrets, &mut issue_counts)
    {
        files.push(entry);
    }

    if files.is_empty() {
        return None;
    }
    let issues = issue_counts.into_iter().map(|(label, count)| format!("{count}x {label}")).collect();
    Some(LogsReport { files_read: files.len(), files, issues })
}

fn read_v2_log(dir: &SafeDir, file_name: &str, label: &str, is_jsonl: bool, homes: &[&str], secrets: &[&str], issue_counts: &mut BTreeMap<String, usize>) -> Option<LogFileReport> {
    let (mut file, bytes) = dir.open_own_file(OsStr::new(file_name)).ok()?;
    let truncated = bytes > LOG_READ_MAX;
    if truncated {
        let _ = file.seek(SeekFrom::Start(bytes - LOG_READ_MAX));
    }
    let mut raw = Vec::new();
    file.take(LOG_READ_MAX).read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let mut lines_read = 0usize;
    let mut error_lines = 0usize;
    let mut warning_lines = 0usize;
    let mut lines = text.lines();
    if truncated {
        // Skip partial first line when reading from the tail.
        let _ = lines.next();
    }
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        lines_read += 1;
        let (is_err, is_warn) = classify_log_line(line, is_jsonl);
        if is_err {
            error_lines += 1;
        } else if is_warn {
            warning_lines += 1;
        }
        if (is_err || is_warn) && issue_counts.len() < ISSUES_MAX {
            let clean = truncate_utf8(&redact_text_with_homes(&format!("{label}: {line}"), homes, secrets), ISSUE_BYTES_MAX);
            *issue_counts.entry(clean).or_default() += 1;
        }
    }
    Some(LogFileReport { name: label.into(), bytes, lines_read, truncated, error_lines, warning_lines })
}

fn classify_log_line(line: &str, is_jsonl: bool) -> (bool, bool) {
    if is_jsonl {
        let Ok(event) = serde_json::from_str::<deckhand_protocol::message::Event>(line) else {
            return (false, false);
        };
        let has_error = match event.what {
            deckhand_protocol::message::Happened::Command(cmd) => !cmd.ok || cmd.code.is_some(),
            deckhand_protocol::message::Happened::PluginExecDone(done) => done.status.refusal.is_some(),
            _ => false,
        };
        return (has_error, false);
    }
    let lower = line.to_ascii_lowercase();
    let is_err = lower.contains("error") || lower.contains("mistake at") || lower.contains("failed") || lower.contains("refuse");
    let is_warn = !is_err && (lower.contains("warn") || lower.contains("no link to") || lower.contains("missing here"));
    (is_err, is_warn)
}

fn format_text(report: &Report) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "Deckhand diagnostics");
    let _ = writeln!(out, "Version:  {}", report.version);
    let _ = writeln!(out, "Platform: {}-{}", report.os, report.arch);
    let _ = writeln!(out, "\nPaths:");
    let _ = writeln!(out, "  run_dir:     {}", report.paths.run_dir.as_deref().unwrap_or("(unset)"));
    let _ = writeln!(out, "  data_dir:    {}", report.paths.data_dir.as_deref().unwrap_or("(unset)"));
    let _ = writeln!(out, "  core_socket: {}", report.paths.core_socket.as_deref().unwrap_or("(unset)"));
    let _ = writeln!(out, "\nCore:");
    let _ = writeln!(out, "  status:    {}", report.core.status);
    let _ = writeln!(out, "  reachable: {}", report.core.reachable);
    if let Some(caller) = &report.core.caller {
        let _ = writeln!(out, "  caller:    {caller}");
    }
    if let Some(commands) = report.core.commands_available {
        let _ = writeln!(out, "  commands:  {commands}");
    }
    let _ = writeln!(out, "\nHolder:");
    let _ = writeln!(out, "  status:    {}", report.holder.status);
    let _ = writeln!(out, "  sockets:   {} found, {} answering", report.holder.sockets_found, report.holder.sockets_answering);
    let _ = writeln!(out, "\nStorage:");
    let _ = writeln!(out, "  data_dir:  {}", if report.storage.data_dir_exists { "present" } else { "missing" });
    if let Some(private) = report.storage.v2_dir_private {
        let _ = writeln!(out, "  v2_mode:   {}", if private { "private (0700)" } else { "too open" });
    }
    let _ = writeln!(
        out,
        "  store:     {}",
        match report.storage.store_bytes {
            Some(bytes) => format!("present ({bytes} bytes)"),
            None => "missing".into(),
        }
    );
    if let Some(logs) = &report.logs {
        let _ = writeln!(out, "\nLogs:");
        for file in &logs.files {
            let _ = writeln!(out, "  {}: {} bytes, {} lines ({} warnings, {} errors)", file.name, file.bytes, file.lines_read, file.warning_lines, file.error_lines);
        }
        for issue in &logs.issues {
            let _ = writeln!(out, "  issue:     {issue}");
        }
    }
    let _ = writeln!(out, "\nEnvironment:");
    for (name, value) in &report.env {
        let _ = writeln!(out, "  {name}: {value}");
    }
    out
}

/// Strips escapes/control chars, redacts known secret formats, active tokens, URL credentials, and home prefixes.
#[cfg(test)]
pub(crate) fn redact_text(input: &str, home: Option<&str>, active_secrets: &[&str]) -> String {
    let homes: Vec<&str> = home.into_iter().collect();
    redact_text_with_homes(input, &homes, active_secrets)
}

fn redact_text_with_homes(input: &str, homes: &[&str], active_secrets: &[&str]) -> String {
    let mut text = strip_escapes_and_controls(input);
    for secret in active_secrets {
        if !secret.is_empty() && text.contains(secret) {
            text = text.replace(secret, REDACTED);
        }
    }
    text = redact_pem_blocks(&text);
    text = redact_url_credentials(&text);
    text = redact_tokens_and_kv(&text);
    let mut prefixes: Vec<&str> = homes.iter().copied().map(|h| h.trim_end_matches('/')).filter(|h| h.len() > 1 && h.starts_with('/')).collect();
    prefixes.sort_by_key(|p| std::cmp::Reverse(p.len()));
    prefixes.dedup();
    for trimmed in prefixes {
        if text.contains(trimmed) {
            text = text.replace(trimmed, "~");
        }
    }
    text
}

fn strip_escapes_and_controls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            i += 1;
            if i < bytes.len() && bytes[i] == b'[' {
                i += 1;
                while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            } else if i < bytes.len() && bytes[i] == b']' {
                i += 1;
                while i < bytes.len() && bytes[i] != 0x07 && bytes[i] != b'\n' {
                    if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == 0x07 {
                    i += 1;
                }
            }
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        if ch == '\n' || ch == '\t' || (!ch.is_control() && ch != '\u{7f}') {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    out
}

fn redact_pem_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("-----BEGIN ") {
        let after = &rest[start..];
        let Some(header_end) = after.find("-----").and_then(|_| after[11..].find("PRIVATE KEY-----")) else {
            out.push_str(&rest[..start + 11]);
            rest = &rest[start + 11..];
            continue;
        };
        out.push_str(&rest[..start]);
        out.push_str(REDACTED_KEY);
        let body_start = start + 11 + header_end + "PRIVATE KEY-----".len();
        let tail = &rest[body_start..];
        if let Some(end_marker) = tail.find("-----END ")
            && let Some(line_end) = tail[end_marker + 9..].find("-----")
        {
            rest = &tail[end_marker + 9 + line_end + 5..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn redact_url_credentials(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(scheme_at) = rest.find("://") {
        let prefix_end = scheme_at + 3;
        out.push_str(&rest[..prefix_end]);
        let after = &rest[prefix_end..];
        let authority_end = after.find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\'' | '<' | '>' | ')')).unwrap_or(after.len());
        let authority = &after[..authority_end];
        if let Some(at) = authority.rfind('@')
            && authority[..at].contains(':')
        {
            out.push_str(REDACTED);
            out.push_str(&authority[at..]);
        } else {
            out.push_str(authority);
        }
        rest = &after[authority_end..];
    }
    out.push_str(rest);
    out
}

const KNOWN_PREFIXES: &[(&str, usize)] = &[
    ("github_pat_", 20),
    ("sk-ant-", 8),
    ("sk-proj-", 8),
    ("sk_live_", 8),
    ("rk_live_", 8),
    ("sk_test_", 8),
    ("rk_test_", 8),
    ("glpat-", 12),
    ("xoxb-", 8),
    ("xoxp-", 8),
    ("xoxa-", 8),
    ("xoxr-", 8),
    ("xoxs-", 8),
    ("AKIA", 8),
    ("AIza", 8),
    ("ghp_", 8),
    ("gho_", 8),
    ("ghu_", 8),
    ("ghs_", 8),
    ("ghr_", 8),
    ("hf_", 12),
    ("npm_", 12),
];

const SECRET_KEYS: &[&str] = &["password", "passwd", "passphrase", "secret", "token", "api_key", "apikey", "access_key", "private_key", "authorization", "credential", "credentials"];

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/' | b'=')
}

fn is_jwt(word: &str) -> bool {
    if !word.starts_with("eyJ") || word.len() < 20 {
        return false;
    }
    let mut parts = word.split('.');
    let Some(h) = parts.next() else { return false };
    let Some(p) = parts.next() else { return false };
    h.len() >= 10 && p.len() >= 6 && word.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn matches_known_secret_shape(word: &str) -> Option<&'static str> {
    if is_jwt(word) {
        return Some(REDACTED_JWT);
    }
    for (prefix, min_rest) in KNOWN_PREFIXES {
        if let Some(rest) = word.strip_prefix(prefix)
            && rest.len() >= *min_rest
            && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Some(REDACTED);
        }
    }
    if let Some(rest) = word.strip_prefix("sk-")
        && rest.len() >= 10
        && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && rest.bytes().any(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
    {
        return Some(REDACTED);
    }
    None
}

fn redact_tokens_and_kv(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.split_inclusive('\n') {
        out.push_str(&redact_line(line));
    }
    out
}

fn redact_line(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    let mut redact_next_word = false;

    while i < bytes.len() {
        let b = bytes[i];
        if is_token_byte(b) {
            let start = i;
            while i < bytes.len() && is_token_byte(bytes[i]) {
                i += 1;
            }
            let word = &line[start..i];
            let lower = word.to_ascii_lowercase();

            if redact_next_word {
                redact_next_word = false;
                if matches!(lower.as_str(), "bearer" | "basic") {
                    out.push_str(word);
                    redact_next_word = true;
                } else if matches!(lower.as_str(), "set" | "unset" | "none" | "null" | "true" | "false") || word == REDACTED {
                    out.push_str(word);
                } else {
                    out.push_str(REDACTED);
                }
                continue;
            }

            if let Some(eq) = word.find('=') {
                let k = &word[..eq];
                let v = &word[eq + 1..];
                let kl = k.to_ascii_lowercase();
                if !v.is_empty() {
                    if SECRET_KEYS.iter().any(|sk| kl.contains(sk)) {
                        out.push_str(k);
                        out.push('=');
                        out.push_str(REDACTED);
                        continue;
                    }
                    if let Some(replacement) = matches_known_secret_shape(v) {
                        out.push_str(k);
                        out.push('=');
                        out.push_str(replacement);
                        continue;
                    }
                }
            }

            if let Some(replacement) = matches_known_secret_shape(word) {
                out.push_str(replacement);
                continue;
            }

            if matches!(lower.as_str(), "bearer" | "basic") {
                out.push_str(word);
                redact_next_word = true;
                continue;
            }

            if SECRET_KEYS.iter().any(|sk| lower.ends_with(sk)) {
                let rest = &line[i..];
                let trimmed = rest.trim_start_matches(['"', '\'', ' ', '\t']);
                if trimmed.starts_with(':') || trimmed.starts_with('=') {
                    redact_next_word = true;
                }
            }
            out.push_str(word);
        } else {
            if b == b'\n' || b == b',' || b == b'}' {
                redact_next_word = false;
            }
            let ch = line[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let end = text.floor_char_boundary(max_bytes);
    text[..end].to_string()
}

fn bound_output(text: &str, max_bytes: usize, is_json: bool) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    if is_json {
        return "{\"truncated\":true,\"error\":\"diagnostics output exceeded byte limit\"}\n".into();
    }
    const MARKER: &str = "\n... (truncated)\n";
    let keep = max_bytes.saturating_sub(MARKER.len());
    let cut = text.floor_char_boundary(keep);
    format!("{}{MARKER}", &text[..cut])
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        os::unix::{
            fs::{PermissionsExt, symlink},
            net::UnixListener,
        },
    };

    use super::*;

    #[test]
    fn parse_args_handles_flags_and_rejects_unknown() {
        assert_eq!(parse_args(&[]).unwrap(), Args::default());
        assert_eq!(
            parse_args(&["--run".into(), "/tmp/r".into(), "--data=/tmp/d".into(), "--json".into()]).unwrap(),
            Args { run: Some("/tmp/r".into()), data: Some("/tmp/d".into()), json: true, help: false }
        );
        assert!(parse_args(&["--run".into()]).is_err());
        assert!(parse_args(&["--bogus".into()]).is_err());
    }

    #[test]
    fn resolve_paths_never_touches_real_home_when_overridden() {
        let panic_home = || -> Option<PathBuf> { panic!("must never consult real user home when overridden") };

        let by_run = resolve_paths(&Args { run: Some("/tmp/custom-run".into()), ..Args::default() }, &KnownEnv::default(), panic_home);
        assert_eq!(by_run.run_dir, Some(PathBuf::from("/tmp/custom-run")));
        assert_eq!(by_run.data_dir, None);

        let by_data = resolve_paths(&Args { data: Some("/tmp/custom-data".into()), ..Args::default() }, &KnownEnv::default(), panic_home);
        assert_eq!(by_data.data_dir, Some(PathBuf::from("/tmp/custom-data")));
        assert_eq!(by_data.run_dir, None);

        let env_sock = KnownEnv { socket: Some("/tmp/custom/core.sock".into()), ..KnownEnv::default() };
        let by_sock = resolve_paths(&Args::default(), &env_sock, panic_home);
        assert_eq!(by_sock.core_socket, Some(PathBuf::from("/tmp/custom/core.sock")));
        assert_eq!(by_sock.run_dir, Some(PathBuf::from("/tmp/custom")));
        assert_eq!(by_sock.data_dir, None);

        let env_home = KnownEnv { home: Some("/tmp/isolated-home".into()), ..KnownEnv::default() };
        let by_home = resolve_paths(&Args::default(), &env_home, panic_home);
        assert!(by_home.data_dir.as_ref().is_some_and(|p| p.starts_with("/tmp/isolated-home")));
        assert!(by_home.run_dir.as_ref().is_some_and(|p| p.starts_with("/tmp/isolated-home")));
    }

    #[test]
    fn redaction_strips_tokens_keys_jwts_urls_and_home_paths() {
        let raw = concat!(
            "\x1b[31mHOME=/Users/secretuser/work\x1b[0m\n",
            "DECKHAND_TOKEN=tok-live-secret-999\n",
            "Authorization: Bearer abcdef1234567890\n",
            "url=https://alice:s3cr3tpass@example.com/repo\n",
            "anthropic=sk-ant-api03-1234567890abcdef\n",
            "gh=ghp_1234567890abcdef1234567890\n",
            "jwt=eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signature1234\n",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----\n"
        );
        let clean = redact_text(raw, Some("/Users/secretuser"), &["tok-live-secret-999"]);
        for leaked in ["secretuser", "tok-live-secret-999", "abcdef1234567890", "s3cr3tpass", "sk-ant-api03", "ghp_123456", "eyJhbGci", "MIIEowIBAAKCAQEA", "\x1b["] {
            assert!(!clean.contains(leaked), "leaked `{leaked}` in:\n{clean}");
        }
        assert!(clean.contains("~/work"), "{clean}");
        assert!(clean.contains(REDACTED), "{clean}");
        assert!(clean.contains(REDACTED_JWT), "{clean}");
        assert!(clean.contains(REDACTED_KEY), "{clean}");
    }

    #[test]
    fn collect_reports_offline_storage_and_redacted_v2_logs() {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let data = dir.path().join("data");
        fs::create_dir_all(places::run_v2(&run)).unwrap();
        fs::create_dir_all(places::data_v2(&data)).unwrap();
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&data, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(places::run_v2(&run), fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(places::data_v2(&data), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(places::store(&data), b"sqlite-bytes").unwrap();
        fs::write(
            places::run_v2(&run).join("core.log"),
            "2026-12-28T01:00:00Z Deckhand: started\n\
             2026-12-28T01:00:01Z Deckhand: error contacting sk-ant-secret12345678\n\
             2026-12-28T01:00:02Z Deckhand: no link to the session holder Bearer SuperSecretToken999\n",
        )
        .unwrap();
        fs::write(places::run_v2(&run).join("holder.log"), "2026-12-28T01:00:00Z deckhand-core[1]: listens on holder-12345678.sock\n").unwrap();
        let ok_ev = deckhand_protocol::message::Event {
            place: deckhand_protocol::message::EventPlace { epoch: deckhand_protocol::number::Serial::from(1u32), seq: deckhand_protocol::number::Count::from(1u32) },
            at: deckhand_protocol::text::Wall::at(1_700_000_000_000),
            what: deckhand_protocol::message::Happened::Command(deckhand_protocol::message::CommandEvent {
                command: deckhand_protocol::version::OrNew::Known(deckhand_protocol::command::CommandName::UpdateCheck),
                by: deckhand_protocol::caller::Caller::UserHere {},
                ok: true,
                arguments: None,
                code: None,
            }),
        };
        let err_ev = deckhand_protocol::message::Event {
            place: deckhand_protocol::message::EventPlace { epoch: deckhand_protocol::number::Serial::from(1u32), seq: deckhand_protocol::number::Count::from(2u32) },
            at: deckhand_protocol::text::Wall::at(1_700_000_000_001),
            what: deckhand_protocol::message::Happened::Command(deckhand_protocol::message::CommandEvent {
                command: deckhand_protocol::version::OrNew::Known(deckhand_protocol::command::CommandName::AgentStart),
                by: deckhand_protocol::caller::Caller::UserHere {},
                ok: false,
                arguments: None,
                code: Some(deckhand_protocol::error::ErrorCode::NotInstalled),
            }),
        };
        let mut cmd_bytes = deckhand_protocol::message::write(&ok_ev);
        cmd_bytes.push(b'\n');
        cmd_bytes.extend(deckhand_protocol::message::write(&err_ev));
        cmd_bytes.push(b'\n');
        fs::write(places::data_v2(&data).join("commands.log"), cmd_bytes).unwrap();

        let known = KnownEnv { home: Some(dir.path().display().to_string()), token: Some("my-secret-token".into()), ..KnownEnv::default() };
        let args = Args { run: Some(run), data: Some(data), json: false, help: false };
        let report = collect(&args, &known, || panic!("must not read real home"));

        assert!(!report.core.reachable);
        assert_eq!(report.core.status, "not found");
        assert_eq!(report.holder.status, "not found");
        assert!(report.storage.data_dir_exists);
        assert_eq!(report.storage.v2_dir_private, Some(true));
        assert!(report.storage.store_exists);
        assert_eq!(report.storage.store_bytes, Some(12));
        assert_eq!(report.env.get("DECKHAND_TOKEN").map(String::as_str), Some("set"));

        let logs = report.logs.as_ref().unwrap();
        assert_eq!(logs.files_read, 3);
        let core_log = logs.files.iter().find(|f| f.name == "run/v2/core.log").unwrap();
        assert_eq!((core_log.lines_read, core_log.error_lines, core_log.warning_lines), (3, 1, 1));
        let cmd_log = logs.files.iter().find(|f| f.name == "v2/commands.log").unwrap();
        assert_eq!((cmd_log.lines_read, cmd_log.error_lines), (2, 1));

        let text = format_text(&report);
        assert!(!text.contains("my-secret-token"), "{text}");
        assert!(!text.contains("sk-ant-secret12345678"), "{text}");
        assert!(!text.contains("SuperSecretToken999"), "{text}");
    }

    #[test]
    fn bound_output_enforces_byte_limit() {
        let huge = "x".repeat(REPORT_BYTES_MAX + 500);
        let bounded = bound_output(&huge, REPORT_BYTES_MAX, false);
        assert!(bounded.len() <= REPORT_BYTES_MAX);
        assert!(bounded.ends_with("... (truncated)\n"));
        let bounded_json = bound_output(&huge, REPORT_BYTES_MAX, true);
        assert!(bounded_json.len() <= REPORT_BYTES_MAX);
        assert!(serde_json::from_str::<serde_json::Value>(&bounded_json).is_ok());
    }

    #[test]
    fn regression_untrusted_socket_never_receives_token() {
        let dir = tempfile::Builder::new().prefix("dh-diag-").tempdir_in("/tmp").unwrap();
        let run = dir.path().join("run");
        let v2 = places::run_v2(&run);
        fs::create_dir_all(&v2).unwrap();
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
        let sock_path = v2.join(places::CORE_SOCKET);
        let listener = UnixListener::bind(&sock_path).unwrap();
        listener.set_nonblocking(true).unwrap();
        // Make socket directory group/world writable (untrusted!).
        fs::set_permissions(&v2, fs::Permissions::from_mode(0o777)).unwrap();

        let known = KnownEnv { home: Some(dir.path().display().to_string()), token: Some("super-secret-bearer-token".into()), ..KnownEnv::default() };
        let args = Args { run: Some(run), data: None, json: true, help: false };
        let report = collect(&args, &known, || panic!("must not read real home"));

        assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "token must NEVER be sent to a socket in a world-writable directory");
        assert!(!report.core.reachable, "untrusted socket must not be treated as reachable: {:?}", report.core);
        assert!(report.core.status.starts_with("untrusted socket"), "status={}", report.core.status);
    }

    #[test]
    fn regression_symlink_parent_or_log_is_never_followed() {
        let dir = tempfile::tempdir().unwrap();
        let secret_dir = dir.path().join("outside");
        fs::create_dir_all(&secret_dir).unwrap();
        fs::set_permissions(&secret_dir, fs::Permissions::from_mode(0o700)).unwrap();
        let secret_file = secret_dir.join("core.log");
        fs::write(&secret_file, "2026-12-28T01:00:00Z Deckhand: error TOP_SECRET_CANARY\n").unwrap();

        // Case 1: `run/v2` is a symlink to `outside`.
        let run1 = dir.path().join("run1");
        fs::create_dir_all(&run1).unwrap();
        symlink(&secret_dir, places::run_v2(&run1)).unwrap();
        let r1 = collect(&Args { run: Some(run1), data: None, json: false, help: false }, &KnownEnv::default(), || panic!("no home"));
        assert!(r1.logs.is_none(), "must not follow symlinked v2 directory: {:?}", r1.logs);

        // Case 2: `run/v2` is real, `core.log` is a symlink to `secret_file`.
        let run2 = dir.path().join("run2");
        fs::create_dir_all(places::run_v2(&run2)).unwrap();
        fs::set_permissions(places::run_v2(&run2), fs::Permissions::from_mode(0o700)).unwrap();
        symlink(&secret_file, places::run_v2(&run2).join("core.log")).unwrap();
        let r2 = collect(&Args { run: Some(run2), data: None, json: false, help: false }, &KnownEnv::default(), || panic!("no home"));
        assert!(r2.logs.is_none(), "must not follow symlinked log file: {:?}", r2.logs);

        // Case 3: `run/v2` is world-writable (0o777): never read logs from untrusted parent.
        let run3 = dir.path().join("run3");
        fs::create_dir_all(places::run_v2(&run3)).unwrap();
        fs::write(places::run_v2(&run3).join("core.log"), "2026-12-28T01:00:00Z Deckhand: error UNTRUSTED_DIR\n").unwrap();
        fs::set_permissions(places::run_v2(&run3), fs::Permissions::from_mode(0o777)).unwrap();
        let r3 = collect(&Args { run: Some(run3), data: None, json: false, help: false }, &KnownEnv::default(), || panic!("no home"));
        assert!(r3.logs.is_none(), "must not read logs from group/world-writable directory: {:?}", r3.logs);
    }

    #[test]
    fn regression_probes_real_v2_store_and_respects_env_home_without_leaking_account_home() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        fs::create_dir_all(places::data_v2(&data)).unwrap();
        fs::set_permissions(places::data_v2(&data), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(places::store(&data), b"real-v2-core-db").unwrap();

        let known = KnownEnv { home: Some(dir.path().display().to_string()), ..KnownEnv::default() };
        let resolved = resolve_paths(&Args::default(), &known, || panic!("must respect $HOME instead of OS account home"));
        assert!(resolved.data_dir.as_ref().is_some_and(|p| p.starts_with(dir.path())), "resolved={resolved:?}");

        let report = collect(&Args { run: None, data: Some(data), json: false, help: false }, &known, || panic!("must not read real home"));
        assert!(report.storage.store_exists, "must probe places::store() (v2/core.db), not store.sqlite");
        assert_eq!(report.storage.store_bytes, Some(15));

        // Even if OS account home appears in text while $HOME differs, redact_text_with_homes hides both!
        let leaked = redact_text_with_homes("log from /Users/realaccount/project and /tmp/custom/work", &["/tmp/custom", "/Users/realaccount"], &[]);
        assert!(!leaked.contains("realaccount"), "{leaked}");
        assert!(!leaked.contains("/tmp/custom"), "{leaked}");
    }

    #[test]
    fn regression_symlinked_run_never_dials_socket_or_reads_logs() {
        let dir = tempfile::Builder::new().prefix("dh-diag-").tempdir_in("/tmp").unwrap();
        let real_run = dir.path().join("real-run");
        let real_v2 = places::run_v2(&real_run);
        fs::create_dir_all(&real_v2).unwrap();
        fs::set_permissions(&real_run, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&real_v2, fs::Permissions::from_mode(0o700)).unwrap();

        let core_listener = UnixListener::bind(real_v2.join(places::CORE_SOCKET)).unwrap();
        core_listener.set_nonblocking(true).unwrap();
        let holder_listener = UnixListener::bind(real_v2.join("holder-12345678.sock")).unwrap();
        holder_listener.set_nonblocking(true).unwrap();
        fs::write(real_v2.join("core.log"), "2026-12-28T01:00:00Z Deckhand: error SYMLINK_CANARY\n").unwrap();

        let evil_run = dir.path().join("evil-run");
        symlink(&real_run, &evil_run).unwrap();

        let known = KnownEnv { home: Some(dir.path().display().to_string()), token: Some("super-secret-token".into()), ..KnownEnv::default() };
        let report = collect(&Args { run: Some(evil_run), data: None, json: true, help: false }, &known, || panic!("no home"));

        assert_eq!(core_listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "must never dial core socket behind symlinked --run");
        assert_eq!(holder_listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "must never dial holder socket behind symlinked --run");
        assert!(!report.core.reachable);
        assert!(!report.core.socket_exists);
        assert!(report.core.status.starts_with("untrusted socket directory"), "status={}", report.core.status);
        assert!(report.paths.core_socket.is_none(), "must not synthesize <run>/v2/core.sock: {:?}", report.paths.core_socket);
        assert!(report.logs.is_none(), "must not read logs behind symlinked --run: {:?}", report.logs);
        assert_eq!((report.holder.sockets_found, report.holder.sockets_answering), (0, 0));
    }

    #[test]
    fn regression_deckhand_socket_in_v2_discovers_v2_logs() {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let v2 = places::run_v2(&run);
        fs::create_dir_all(&v2).unwrap();
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&v2, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(v2.join("core.log"), "2026-12-28T01:00:00Z Deckhand: started\n").unwrap();
        fs::write(v2.join("holder.log"), "2026-12-28T01:00:00Z deckhand-core[1]: listens\n").unwrap();

        let sock = v2.join(places::CORE_SOCKET);
        let known = KnownEnv { home: Some(dir.path().display().to_string()), socket: Some(sock.display().to_string()), ..KnownEnv::default() };
        let resolved = resolve_paths(&Args::default(), &known, || panic!("no home"));
        assert_eq!(resolved.run_dir, Some(run));
        assert_eq!(resolved.core_socket, Some(sock));

        let report = collect(&Args::default(), &known, || panic!("no home"));
        let logs = report.logs.as_ref().expect("must discover v2 logs from DECKHAND_SOCKET=<run>/v2/core.sock");
        assert_eq!(logs.files_read, 2, "{logs:?}");
        assert!(logs.files.iter().any(|f| f.name == "run/v2/core.log"), "{logs:?}");
        assert!(logs.files.iter().any(|f| f.name == "run/v2/holder.log"), "{logs:?}");
    }
}
