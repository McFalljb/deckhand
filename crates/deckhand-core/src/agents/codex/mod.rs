//! Codex: a terminal with per-run hooks, or a separate app-server on pipes. Never two writers for one thread.
mod chats;
#[cfg(test)]
mod proofs;
mod server;

use crate::{
    acp,
    engine::{
        Cx, On,
        io::{
            Outside,
            files::{Files, Kind, Last},
        },
    },
    harness::{self, Can, Cans, Do, Facts, Folder, Found, Give, Harness, Installs, Keeps, Own, Ready, Started, Talk, Types, Way, What, Which},
    model::{Model, place::Place},
};
pub use chats::codex_titles;
use deckhand_protocol::{
    activity::Reporter,
    agent::Confinement,
    environment::{SOCKET, TOKEN},
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId},
    version::Release,
    which::OrAll,
};
use serde_json::json;
pub(crate) use server::DIALECT;
use sha2::{Digest, Sha256};
use std::time::Duration;

pub struct Codex;
const INTEGRATED: Release = Release { major: 0, minor: 163, patch: 0 };
const PLAIN: &str = "Codex before 0.163.0 runs in a plain terminal without hooks, status, Deckhand tools or automatic typing. Update Codex and restart the tab.";
const TERMINAL: Cans = Cans {
    goes_on: Can::Yes,
    copies: Can::No("Codex can't start a copy here."),
    first_prompt: Can::NotYet("Wait for Codex to be ready."),
    model: Can::Yes,
    thinking: Can::Yes,
    prompt: Can::Yes,
    interrupt: Can::No("Press Esc in Codex's terminal."),
    reload: Can::No("Restart Codex to load settings again."),
    rename: Can::No("Rename the thread in Codex."),
    switch: Can::No("Restart Codex with the model you want."),
};
const FACTS: Facts = Facts {
    harness: "codex",
    name: "Codex",
    program: "codex",
    home: ".codex",
    home_var: None,
    installs: &Installs {
        folders: &[Folder { var: None, at: &[".local/bin"], inside: "", keeps: Keeps::Programs }],
        npm: Some("@openai/codex"),
        called: &["codex"],
        versions: Some("/packages/standalone/releases/"),
    },
    accounts: Some(&harness::CODEXS_ACCOUNTS),
    flags: &harness::CODEXS_FLAGS,
    ways: &[
        Way { terminal: true, from: INTEGRATED, reporter: Reporter::Hooks, can: TERMINAL },
        Way { terminal: true, from: Release { major: 0, minor: 157, patch: 0 }, reporter: Reporter::Hooks, can: Cans { first_prompt: Can::No(PLAIN), prompt: Can::No(PLAIN), ..TERMINAL } },
        Way { terminal: false, from: INTEGRATED, reporter: Reporter::Hooks, can: Cans { interrupt: Can::Yes, ..TERMINAL } },
    ],
    types: Some(&Types {
        commands: &['/', '!', '$'],
        words: &[
            ("@", None),
            (
                "$",
                Some(&[
                    'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q', 'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z', 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J',
                    'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z', '_',
                ]),
            ),
        ],
        paste: ["\x1b[200~", "\x1b[201~"],
        enter: "\r",
        rests: Duration::from_millis(80),
        begins_silent: true,
    }),
};
impl Harness for Codex {
    fn facts(&self) -> &'static Facts {
        &FACTS
    }
    fn capabilities(&self) -> harness::Capabilities {
        use deckhand_protocol::command::agents::{Applies, Support};
        use harness::LibraryCap;
        const DELIVER: &[&str] = &["read", "deliver"];
        const LIB: &[LibraryCap] = &[
            LibraryCap { kind: "instructions", can: DELIVER, applies: Applies::NextStart, managed_elsewhere: false, note: None },
            LibraryCap { kind: "skills", can: DELIVER, applies: Applies::NextStart, managed_elsewhere: false, note: None },
            LibraryCap { kind: "agents", can: DELIVER, applies: Applies::NextStart, managed_elsewhere: false, note: None },
        ];
        harness::Capabilities {
            isolation: Support::Partly,
            isolation_note: Some("Retains Codex home and sign-in; stages Deckhand skills, agents, and instructions without hiding every user setting."),
            instructions: &["AGENTS.md", "AGENTS.override.md"],
            library: LIB,
        }
    }
    fn plain_terminal(&self, way: &Way) -> Option<&'static str> {
        (way.terminal && way.from < INTEGRATED).then_some(PLAIN)
    }
    fn pins_home(&self, way: &Way) -> bool {
        !way.terminal
    }
    fn skip_saved_flags(&self, way: &Way, flags: &[String]) -> Option<&'static str> {
        // Never discard a sandbox, approval or profile restriction. Skipping the bypass only removes authority.
        (!way.terminal && flags.iter().all(|s| matches!(s.as_str(), "--no-alt-screen" | "--strict-config" | "--dangerously-bypass-approvals-and-sandbox")))
            .then_some("Saved Codex terminal flags do not apply to this app-server. Its normal approval and sandbox settings apply.")
    }
    fn check_installation(&self, files: &mut dyn Files, data: &Place, installed: Option<&str>) -> Result<(), Refusal> {
        let cli = cli(data, installed)?;
        if !files.at(&cli, Last::Itself).is_ok_and(|found| found.is.is_some_and(|it| it.kind == Kind::File && it.size > 0 && it.mode & 0o111 != 0)) {
            return Err(Refusal::new(ErrorCode::NotInstalled, "Deckhand's CLI for Codex is missing. Reinstall Deckhand."));
        }
        Ok(())
    }
    fn plan(&self, ready: &Ready<'_>) -> Result<Own, Refusal> {
        if !ready.shell || ready.tools.is_some_and(|it| it.only.is_some() || !it.without.is_empty() || matches!(it.servers, Some(OrAll::This(_)))) {
            return Err(Refusal::new(ErrorCode::CantNarrow, "Codex can't be limited to the tools of this profile."));
        }
        let mut args = vec![];
        let terminal = ready.way.terminal;
        match &ready.wish.talk {
            Talk::New => (),
            Talk::GoesOn { conversation, .. } => {
                let id = uuid(conversation)?;
                if terminal {
                    args.extend(["resume".into(), id.into()]);
                }
            }
            Talk::CopyOf(_) => return Err(Refusal::new(ErrorCode::Unsupported, "Codex can't start a copy here.")),
        }
        let flags = &ready.wish.chosen.flags;
        if terminal {
            args.extend(flags.iter().cloned());
            args.extend(["--no-daemon".into(), "-C".into(), ready.wish.folder.clone().into()]);
        } else {
            if !flags.is_empty() {
                return Err(Refusal::new(ErrorCode::Unsupported, "Terminal flags don't apply to the Codex app-server."));
            }
            args.push("app-server".into());
        }
        if let Some((model, _)) = &ready.applied.model {
            if model.as_str().trim().is_empty() || model.as_str().starts_with('-') {
                return Err(Refusal::new(ErrorCode::BadArguments, "Choose a Codex model, not another flag."));
            }
            if terminal {
                args.extend(["--model".into(), model.as_str().into()]);
            }
        }
        if let Some((effort, _)) = &ready.applied.thinking {
            args.extend(["-c".into(), format!("model_reasoning_effort={}", json!(effort.as_str()))]);
        }
        if self.plain_terminal(ready.way).is_none() {
            let cli = String::from(cli(ready.data, ready.installed)?);
            if terminal {
                hooks(&mut args, &cli);
            }
            // A sandboxed shell isn't known to reach the socket: include the read and run tools.
            // Codex deep-merges settings. A disabled user entry must not silently disable this run's tools.
            args.extend([
                "-c".into(),
                format!(r#"mcp_servers.deckhand={{enabled=true,command={},args=["mcp","--profile","codex","--no-shell"],env_vars=["{SOCKET}","{TOKEN}"],tool_timeout_sec=620}}"#, json!(cli)),
            ]);
        }
        Ok(Own { args, sets: Default::default(), conversation: None, confinement: Confinement::NotKnown, shell: true })
    }
    fn plan_with_library(&self, ready: &Ready<'_>, inputs: &harness::LaunchInputs<'_>) -> Result<Own, Refusal> {
        let mut own = self.plan(ready)?;
        if self.plain_terminal(ready.way).is_some() || ready.program.version.is_none_or(|release| release < INTEGRATED) {
            return Err(Refusal::new(ErrorCode::Unsupported, "A staged library requires a verified Codex release of at least 0.163.0."));
        }
        let mut words = inputs.args.iter();
        while let Some(flag) = words.next() {
            if flag != "-c" || !words.next().is_some_and(|setting| library_setting(inputs.stage_dir, setting)) {
                return Err(Refusal::new(ErrorCode::BadArguments, "Invalid staged Codex configuration."));
            }
        }
        let sets = inputs.environment(FACTS.harness)?;
        if !ready.way.terminal && !sets.is_empty() {
            return Err(Refusal::new(ErrorCode::Unsupported, "Codex app-server cannot receive staged instructions without session hooks."));
        }
        own.sets.extend(sets);
        own.args.extend_from_slice(inputs.args);
        Ok(own)
    }
    fn check_resume(&self, folder: &Place, chat: &harness::Conversation) -> Result<(), Refusal> {
        if chat.folder.as_ref() != Some(folder) {
            return Err(Refusal::new(ErrorCode::Gone, "Resume this Codex thread in its original folder."));
        }
        Ok(())
    }
    fn find(&self, outside: &mut dyn Outside, home: &Place, which: Which<'_>) -> Found {
        chats::find(outside, home, which)
    }
    fn open_for(&self, cx: &mut Cx<'_>, agent: AgentId, it: &Started, opening: harness::Opening<'_>) -> Result<(), Refusal> {
        if !it.terminal {
            let home = opening.resolved_home.ok_or_else(|| Refusal::new(ErrorCode::NotReadable, "The selected Codex home could not be resolved."))?;
            server::open(cx, agent, it, home, opening.one_shot)?;
        }
        Ok(())
    }
    fn ready(&self, model: &Model, agent: AgentId, what: &Do) -> Can {
        let Some(it) = harness::started(model, agent).filter(|it| !it.terminal) else { return Can::Yes };
        match acp::channel(model, it.child) {
            Some(ch) if !ch.is_open() || ch.stdin_closed => Can::No("The Codex app-server stopped."),
            Some(ch) if ch.session_id.is_some() => {
                if matches!(what, Do::Interrupt) && ch.turn.as_ref().is_none_or(|t| t.cancelling) {
                    Can::NotYet("There is no Codex turn left to interrupt.")
                } else if ch.turn.is_some() && matches!(what, Do::Prompt(_)) {
                    Can::NotYet("Codex is still working.")
                } else {
                    Can::Yes
                }
            }
            _ => Can::NotYet("Waiting for Codex to confirm its account and thread."),
        }
    }
    fn act(&self, cx: &mut Cx<'_>, agent: AgentId, what: Do) -> Result<On<()>, Refusal> {
        let it = harness::started(cx.model, agent).expect("can checked the running program");
        if !it.terminal {
            return server::act(cx, agent, what);
        }
        let Do::Prompt(text) = what else { return Err(Refusal::new(ErrorCode::Unsupported, "Use Codex's terminal for this.")) };
        Ok(harness::until_taken(harness::give(cx, agent, Give { what: What::Prompt(text), within: None })?, Duration::from_secs(3600)))
    }
}
// Never forward arbitrary -c settings: sandbox, approvals, hooks and Deckhand's MCP server are not library choices.
fn library_setting(stage: &Place, setting: &str) -> bool {
    let identifier = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    if let Some(name) = setting.strip_prefix("mcp_servers.").and_then(|s| s.strip_suffix(".enabled=false")) {
        return identifier(name) && name != "deckhand";
    }
    if let Some((role, value)) = setting.strip_prefix("agents.deckhand_").and_then(|s| s.split_once(".config_file=")) {
        return identifier(role) && stage.inside(&format!("agents/deckhand-{role}.toml")).is_some_and(|file| serde_json::to_string(&file).is_ok_and(|quoted| quoted == value));
    }
    setting == "skills.bundled.enabled=false"
}
fn uuid(id: &ConversationId) -> Result<&str, Refusal> {
    let name = id.local.as_str();
    if id.machine.is_none() && name.len() == 36 && name.bytes().enumerate().all(|(i, b)| if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() }) {
        Ok(name)
    } else {
        Err(Refusal::new(ErrorCode::BadArguments, "This isn't a Codex thread id."))
    }
}
fn cli(data: &Place, installed: Option<&str>) -> Result<Place, Refusal> {
    let bin = if cfg!(target_os = "macos") { "Deckhand Core.app/Contents/MacOS/deckhand" } else { "deckhand" };
    data.inside(&format!("v2/core/{}/{bin}", installed.unwrap_or("chosen/current")))
        .filter(|it| it.path().to_str().is_some_and(|s| !s.contains(char::is_control)))
        .ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Codex can't use this path to Deckhand."))
}
// Codex normalizes command handlers before hashing their compact, key-sorted JSON.
fn hash(event: &str, command: &str) -> String {
    let normalized = json!({"event_name":event,"hooks":[{"async":false,"command":command,"timeout":10,"type":"command"}]});
    format!("sha256:{}", deckhand_protocol::text::Sha256(Sha256::digest(normalized.to_string()).into()))
}
fn hooks(args: &mut Vec<String>, cli: &str) {
    let cli = cli.replace('\'', "'\\''");
    let mut state = vec![];
    for (event, key, arg) in [
        ("SessionStart", "session_start", "session-start"),
        ("UserPromptSubmit", "user_prompt_submit", "prompt-submit"),
        ("PermissionRequest", "permission_request", "permission"),
        ("Stop", "stop", "stop"),
    ] {
        let command = format!("'{cli}' hook codex-{arg}");
        args.extend(["-c".into(), format!(r#"hooks.{event}=[{{hooks=[{{type="command",command={},timeout=10}}]}}]"#, json!(command))]);
        state.push(format!(r#""/<session-flags>/config.toml:{key}:0:0"={{trusted_hash="{}"}}"#, hash(key, &command)));
    }
    args.extend(["-c".into(), format!("hooks.state={{{}}}", state.join(","))]);
}
