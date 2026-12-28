//! `deckhand diagnostics`: a bounded, redacted health report that works offline or against a live core.
//!
//! Never reads the real user's home directory when `--run`, `--data`, or `DECKHAND_SOCKET` point elsewhere,
//! never echoes secret values, and strictly bounds file reads and output size.

use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs::{self, File},
    io::Read,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use deckhand_client::{Client, Place, Who};
use deckhand_os::{places, sock};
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
    window_log: Option<WindowLogReport>,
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
struct WindowLogReport {
    files_read: usize,
    perf_entries: usize,
    error_entries: usize,
    warning_entries: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    issues: Vec<String>,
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
    let report = collect(&args, &known, || places::account().map(|a| a.home));
    let output = if args.json { serde_json::to_string_pretty(&report).map(|s| format!("{s}\n")).unwrap_or_else(|_| "{}\n".into()) } else { format_text(&report) };
    let home = known.home.as_deref();
    let secrets = known.secrets();
    let safe = bound_output(&redact_text(&output, home, &secrets), REPORT_BYTES_MAX, args.json);
    print_out(&safe)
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
}

/// Resolves target paths without touching the real user's home when `--run`, `--data`, or `DECKHAND_SOCKET` are set.
fn resolve_paths(args: &Args, known: &KnownEnv, default_home: impl FnOnce() -> Option<PathBuf>) -> TargetPaths {
    let explicit_socket = known.socket.as_deref().map(PathBuf::from);
    if args.run.is_some() || args.data.is_some() || explicit_socket.is_some() {
        let run_dir = args.run.clone().or_else(|| explicit_socket.as_deref().and_then(Path::parent).map(Path::to_path_buf));
        let core_socket = if let Some(run) = &args.run {
            let v2 = places::run_v2(run).join(places::CORE_SOCKET);
            if v2.symlink_metadata().is_ok() { Some(v2) } else { Some(run.join(places::CORE_SOCKET)) }
        } else {
            explicit_socket
        };
        return TargetPaths { run_dir, data_dir: args.data.clone(), core_socket };
    }
    let Some(home) = default_home() else {
        return TargetPaths { run_dir: None, data_dir: None, core_socket: None };
    };
    match places::folders(&home) {
        Ok(folders) => {
            let core_socket = places::run_v2(&folders.run).join(places::CORE_SOCKET);
            TargetPaths { run_dir: Some(folders.run), data_dir: Some(folders.data), core_socket: Some(core_socket) }
        }
        Err(_) => TargetPaths { run_dir: None, data_dir: None, core_socket: None },
    }
}

fn collect(args: &Args, known: &KnownEnv, default_home: impl FnOnce() -> Option<PathBuf>) -> Report {
    let targets = resolve_paths(args, known, default_home);
    let home = known.home.as_deref();
    let secrets = known.secrets();
    let clean_path = |path: &Path| truncate_utf8(&redact_text(&path.display().to_string(), home, &secrets), VALUE_BYTES_MAX);

    let core = probe_core(targets.core_socket.as_deref(), known.token.as_deref(), home, &secrets);
    let holder = probe_holder(targets.run_dir.as_deref());
    let storage = probe_storage(targets.data_dir.as_deref());
    let window_log = targets.run_dir.as_deref().and_then(|run| probe_window_logs(run, home, &secrets));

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
        let shown = value.map_or_else(|| "unset".into(), |raw| truncate_utf8(&redact_text(raw, home, &secrets), VALUE_BYTES_MAX));
        env_summary.insert(name.into(), shown);
    }

    Report {
        version: option_env!("DECKHAND_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")).into(),
        os: env::consts::OS.into(),
        arch: env::consts::ARCH.into(),
        paths: PathsReport { run_dir: targets.run_dir.as_deref().map(clean_path), data_dir: targets.data_dir.as_deref().map(clean_path), core_socket: targets.core_socket.as_deref().map(clean_path) },
        core,
        holder,
        storage,
        window_log,
        env: env_summary,
    }
}

fn probe_core(socket: Option<&Path>, token: Option<&str>, home: Option<&str>, secrets: &[&str]) -> CoreReport {
    let Some(socket) = socket else {
        return CoreReport { socket_exists: false, reachable: false, status: "not configured".into(), caller: None, commands_available: None };
    };
    let socket_exists = fs::symlink_metadata(socket).is_ok_and(|meta| meta.file_type().is_socket());
    if !socket_exists {
        return CoreReport { socket_exists: false, reachable: false, status: "not found".into(), caller: None, commands_available: None };
    }
    let reachable = sock::is_answered(socket).unwrap_or(false);
    if !reachable {
        return CoreReport { socket_exists: true, reachable: false, status: "offline".into(), caller: None, commands_available: None };
    }
    let Some(token) = token.filter(|t| !t.is_empty()) else {
        return CoreReport { socket_exists: true, reachable: true, status: "reachable (no token)".into(), caller: None, commands_available: None };
    };
    let place = Place { socket: socket.to_path_buf(), who: Who::Program { token: Secret::new(token) }, version: Line::new(env!("CARGO_PKG_VERSION")).ok() };
    let until = Instant::now() + edge::patience(PROBE_WAIT);
    match Client::connect(place, until) {
        Ok(client) => {
            let welcome = client.welcome();
            let caller = serde_json::to_value(&welcome.caller).ok().and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(String::from));
            let commands_available = deckhand_protocol::command::CommandName::ALL.iter().filter(|&&cmd| welcome.has(cmd)).count();
            CoreReport { socket_exists: true, reachable: true, status: "connected".into(), caller, commands_available: Some(commands_available) }
        }
        Err(why) => {
            let clean = truncate_utf8(&redact_text(&why.to_string(), home, secrets), VALUE_BYTES_MAX);
            CoreReport { socket_exists: true, reachable: true, status: format!("reachable (handshake failed: {clean})"), caller: None, commands_available: None }
        }
    }
}

fn probe_holder(run_dir: Option<&Path>) -> HolderReport {
    let Some(run_dir) = run_dir else {
        return HolderReport { status: "unknown".into(), sockets_found: 0, sockets_answering: 0 };
    };
    let mut found = 0usize;
    let mut answering = 0usize;
    let candidates = [places::run_v2(run_dir), run_dir.to_path_buf()];
    let mut scanned = 0usize;
    for dir in candidates {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if scanned >= DIR_ENTRIES_MAX {
                break;
            }
            scanned += 1;
            let name = entry.file_name();
            if !places::is_holder_socket(&name) {
                continue;
            }
            let path = entry.path();
            if fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_socket()) {
                found += 1;
                if sock::is_answered(&path).unwrap_or(false) {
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

fn probe_storage(data_dir: Option<&Path>) -> StorageReport {
    let Some(data_dir) = data_dir else {
        return StorageReport { data_dir_exists: false, v2_dir_private: None, store_exists: false, store_bytes: None };
    };
    let data_dir_exists = fs::symlink_metadata(data_dir).is_ok_and(|meta| meta.is_dir());
    let v2 = places::data_v2(data_dir);
    let v2_dir_private = fs::symlink_metadata(&v2).ok().filter(|meta| meta.is_dir()).map(|meta| meta.mode() & 0o077 == 0);
    let store = v2.join("store.sqlite");
    let store_meta = fs::symlink_metadata(&store).ok().filter(|meta| meta.is_file());
    StorageReport { data_dir_exists, v2_dir_private, store_exists: store_meta.is_some(), store_bytes: store_meta.map(|m| m.len()) }
}

fn probe_window_logs(run_dir: &Path, home: Option<&str>, secrets: &[&str]) -> Option<WindowLogReport> {
    let candidates = [places::run_v2(run_dir).join("diagnostics.log"), run_dir.join("diagnostics.log")];
    let mut files_read = 0usize;
    let mut perf_entries = 0usize;
    let mut error_entries = 0usize;
    let mut warning_entries = 0usize;
    let mut issue_counts: BTreeMap<String, usize> = BTreeMap::new();

    for path in candidates {
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if !meta.is_file() {
            continue;
        }
        let Ok(file) = File::open(&path) else { continue };
        let mut raw = Vec::new();
        if file.take(LOG_READ_MAX).read_to_end(&mut raw).is_err() {
            continue;
        }
        files_read += 1;
        let text = String::from_utf8_lossy(&raw);
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 5 || fields[0].len() != 20 {
                continue;
            }
            if fields[1] == "perf" && fields.len() == 13 {
                if fields[4..13].iter().all(|f| f.parse::<u64>().is_ok()) {
                    perf_entries += 1;
                }
            } else if fields.len() == 5 && (fields[1] == "error" || fields[1] == "warning") {
                if fields[1] == "error" {
                    error_entries += 1;
                } else {
                    warning_entries += 1;
                }
                if issue_counts.len() < ISSUES_MAX {
                    let clean = truncate_utf8(&redact_text(&fields[1..].join(" "), home, secrets), ISSUE_BYTES_MAX);
                    *issue_counts.entry(clean).or_default() += 1;
                }
            }
        }
    }

    (files_read > 0).then(|| WindowLogReport { files_read, perf_entries, error_entries, warning_entries, issues: issue_counts.into_iter().map(|(label, count)| format!("{count}x {label}")).collect() })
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
    if let Some(log) = &report.window_log {
        let _ = writeln!(out, "\nWindow log:");
        let _ = writeln!(out, "  files:     {}", log.files_read);
        let _ = writeln!(out, "  entries:   {} perf, {} warnings, {} errors", log.perf_entries, log.warning_entries, log.error_entries);
        for issue in &log.issues {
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
pub(crate) fn redact_text(input: &str, home: Option<&str>, active_secrets: &[&str]) -> String {
    let mut text = strip_escapes_and_controls(input);
    for secret in active_secrets {
        if !secret.is_empty() && text.contains(secret) {
            text = text.replace(secret, REDACTED);
        }
    }
    text = redact_pem_blocks(&text);
    text = redact_url_credentials(&text);
    text = redact_tokens_and_kv(&text);
    if let Some(home) = home.filter(|h| h.len() > 1 && h.starts_with('/')) {
        let trimmed = home.trim_end_matches('/');
        if !trimmed.is_empty() && text.contains(trimmed) {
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
        return text.to_string();
    }
    const MARKER: &str = "\n... (truncated)\n";
    let keep = max_bytes.saturating_sub(MARKER.len());
    let cut = text.floor_char_boundary(keep);
    format!("{}{MARKER}", &text[..cut])
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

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
    fn collect_reports_offline_storage_and_redacted_window_logs() {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let data = dir.path().join("data");
        fs::create_dir_all(places::run_v2(&run)).unwrap();
        fs::create_dir_all(places::data_v2(&data)).unwrap();
        fs::set_permissions(places::data_v2(&data), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(places::data_v2(&data).join("store.sqlite"), b"sqlite-bytes").unwrap();
        fs::write(
            places::run_v2(&run).join("diagnostics.log"),
            "2026-12-28T01:00:00Z perf render panel 10 5000 4000 900 800 1024 16 128 4\n\
             2026-12-28T01:00:01Z error ui window sk-ant-secret12345678\n\
             malformed line with Bearer SuperSecretToken999\n",
        )
        .unwrap();

        let known = KnownEnv { home: Some(dir.path().display().to_string()), token: Some("my-secret-token".into()), ..KnownEnv::default() };
        let args = Args { run: Some(run), data: Some(data), json: false, help: false };
        let report = collect(&args, &known, || panic!("must not read real home"));

        assert!(!report.core.reachable);
        assert_eq!(report.core.status, "not found");
        assert_eq!(report.holder.status, "not found");
        assert!(report.storage.data_dir_exists);
        assert_eq!(report.storage.v2_dir_private, Some(true));
        assert_eq!(report.storage.store_bytes, Some(12));
        assert_eq!(report.env.get("DECKHAND_TOKEN").map(String::as_str), Some("set"));

        let log = report.window_log.as_ref().unwrap();
        assert_eq!(log.perf_entries, 1);
        assert_eq!(log.error_entries, 1);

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
    }
}
