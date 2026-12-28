//! GitHub Copilot CLI runs in its own terminal. Its plugin invokes `deckhand hook`; each invocation reports through
//! `agent.report` as that very child. There is no second source of truth for its turns here.

mod chats;
#[cfg(test)]
mod proofs;

use std::time::Duration;

pub use chats::copilot_skills;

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

use crate::{
    engine::{
        Cx, On,
        io::{
            Outside,
            files::{Files, Kind, Last},
        },
    },
    harness::{self, Accounts, Can, Cans, Do, Facts, Folder, Found, Give, Harness, Has, Installs, Keeps, Models, Own, Ready, Talk, Types, Way, What, Which},
    model::place::Place,
};

pub struct Copilot;

const FACTS: Facts = Facts {
    harness: "copilot",
    name: "Copilot CLI",
    program: "copilot",
    installs: &Installs {
        folders: &[Folder { var: None, at: &[".local/bin"], inside: "", keeps: Keeps::Programs }],
        npm: Some("@github/copilot"),
        called: &["copilot-cli", "copilot"],
        versions: None,
    },
    home: ".copilot",
    home_var: None,
    accounts: Some(&Accounts { var: Some("COPILOT_HOME"), marks: &["session-state"], sign_ins: &[], beside: &[], nested: false, shared: None }),
    flags: &harness::COPILOTS_FLAGS,
    ways: &[Way {
        terminal: true,
        from: Release { major: 1, minor: 0, patch: 119 },
        reporter: Reporter::Hooks,
        can: Cans {
            goes_on: Can::Yes,
            copies: Can::No("Copilot can't start from a copy of a conversation."),
            first_prompt: Can::NotYet("Copilot takes its first message after a hook reports."),
            model: Can::Yes,
            thinking: Can::Yes,
            prompt: Can::Yes,
            interrupt: Can::No("Press Esc in Copilot's terminal."),
            reload: Can::No("Restart Copilot to load its settings again."),
            rename: Can::No("Rename this conversation in Copilot."),
            switch: Can::No("Choose another model in Copilot."),
        },
    }],
    types: Some(&Types { commands: &['/', '!', '@'], words: &[("@", None)], paste: ["\x1b[200~", "\x1b[201~"], enter: "\r", rests: Duration::from_millis(80), begins_silent: false }),
};

impl Harness for Copilot {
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
            isolation_note: Some(
                "Retains Copilot home and sign-in; disables built-in and user MCP servers (--disable-builtin-mcps, --disable-mcp-server) while staging Deckhand skills, agents, and instructions.",
            ),
            instructions: &["copilot-instructions.md"],
            library: LIB,
        }
    }
    fn has(&self) -> Has<'static> {
        Has {
            words: &[("read", &["read", "ls"]), ("search", &["grep", "glob"]), ("edit", &["edit", "write"]), ("execute", &["bash"]), ("web", &["web_search", "web_fetch"])],
            tools: None,
            models: Models::Any,
        }
    }
    fn check_installation(&self, files: &mut dyn Files, data: &Place, installed: Option<&str>) -> Result<(), Refusal> {
        let (cli, plugin) = installation(data, installed)?;
        let missing = || Refusal::new(ErrorCode::NotInstalled, "Deckhand's CLI or Copilot plugin is missing. Reinstall Deckhand.");
        for (path, executable) in [(cli, true), (plugin.inside("plugin.json").ok_or_else(missing)?, false), (plugin.inside("hooks/hooks.json").ok_or_else(missing)?, false)] {
            let found = files.at(&path, Last::Itself).map_err(|_| missing())?;
            if !found.is.is_some_and(|it| it.kind == Kind::File && it.size > 0 && (!executable || it.mode & 0o111 != 0)) {
                return Err(missing());
            }
        }
        Ok(())
    }
    fn plan(&self, ready: &Ready<'_>) -> Result<Own, Refusal> {
        let conversation = match &ready.wish.talk {
            Talk::New => ConversationId::named(ready.fresh).expect("a UUID"),
            Talk::GoesOn { conversation, .. } => conversation.clone(),
            Talk::CopyOf(_) => return Err(Refusal::new(ErrorCode::Unsupported, "Copilot can't copy a conversation.")),
        };
        let id = uuid(&conversation)?;
        if !ready.shell || ready.tools.is_some_and(|it| it.only.is_some() || !it.without.is_empty() || matches!(it.servers, Some(OrAll::This(_)))) {
            return Err(Refusal::new(ErrorCode::CantNarrow, "Copilot can't be limited to the tools of this profile."));
        }
        let (cli, plugin) = installation(ready.data, ready.installed)?;
        let cli = String::from(cli);
        let flags = &ready.wish.chosen.flags;
        let shell = !flags.windows(2).any(|pair| pair == ["--deny-tool", "shell"]) && !flags.iter().any(|flag| flag == "--deny-tool=shell");
        let mut mcp = vec!["mcp", "--profile", FACTS.harness];
        if !shell {
            mcp.push("--no-shell");
        }
        let config = json!({"mcpServers":{"deckhand":{
            "type":"local", "command":cli, "args":mcp, "tools":["*"],
            "env":{(SOCKET):format!("${{{SOCKET}}}"), (TOKEN):format!("${{{TOKEN}}}")}
        }}});
        let mut args = vec!["--plugin-dir".into(), plugin.into(), "--additional-mcp-config".into(), config.to_string(), "--session-id".into(), id.into()];
        for (flag, value) in [("--model", &ready.applied.model), ("--effort", &ready.applied.thinking)] {
            if let Some((value, _)) = value {
                if value.as_str().starts_with('-') || value.as_str().trim().is_empty() {
                    return Err(Refusal::new(ErrorCode::BadArguments, format!("Copilot needs a value for {flag}, not another flag.")));
                }
                args.extend([flag.into(), value.as_str().into()]);
            }
        }
        args.extend(flags.iter().cloned());
        let sets = [("DECKHAND_CLI".into(), Some(cli)), ("DECKHAND_COPILOT_SESSION".into(), Some(id.into()))].into();
        Ok(Own { args, sets, conversation: Some(conversation), confinement: Confinement::NotKnown, shell })
    }
    fn plan_with_library(&self, ready: &Ready<'_>, inputs: &harness::LaunchInputs<'_>) -> Result<Own, Refusal> {
        let mut own = self.plan(ready)?;
        let mut words = inputs.args.iter();
        while let Some(flag) = words.next() {
            let allowed = match flag.as_str() {
                "--plugin-dir" => words.next().is_some_and(|path| path == inputs.stage_dir.told().as_str()),
                "--disable-builtin-mcps" => true,
                _ => flag
                    .strip_prefix("--disable-mcp-server=")
                    .is_some_and(|name| !name.is_empty() && name != "deckhand" && !name.starts_with('-') && !name.contains(['=', '\0']) && !name.contains(char::is_whitespace)),
            };
            if !allowed {
                return Err(Refusal::new(ErrorCode::BadArguments, "Invalid staged Copilot plugin or MCP option."));
            }
        }
        own.sets.extend(inputs.environment(FACTS.harness)?);
        own.args.extend_from_slice(inputs.args);
        Ok(own)
    }
    fn find(&self, outside: &mut dyn Outside, home: &Place, which: Which<'_>) -> Found {
        chats::find(outside, home, which)
    }
    fn act(&self, cx: &mut Cx<'_>, agent: AgentId, what: Do) -> Result<On<()>, Refusal> {
        let Do::Prompt(text) = what else { return Err(Refusal::new(ErrorCode::Unsupported, "Use Copilot's terminal for this.")) };
        let held = harness::give(cx, agent, Give { what: What::Prompt(text), within: None })?;
        Ok(harness::until_taken(held, Duration::from_secs(3600)))
    }
}

// The installed core includes both. Never search the project's PATH for the CLI that gets this program's token.
fn installation(data: &Place, installed: Option<&str>) -> Result<(Place, Place), Refusal> {
    let (cli, plugin) = if cfg!(target_os = "macos") { ("Deckhand Core.app/Contents/MacOS/deckhand", "Deckhand Core.app/Contents/Resources/integrations/copilot") } else { ("deckhand", "copilot") };
    let folder = installed.unwrap_or("chosen/current");
    let at = |name: &str| {
        data.inside(&format!("v2/core/{folder}/{name}"))
            .filter(|path| path.path().to_str().is_some_and(|it| !it.contains("${") && !it.contains(char::is_control)))
            .ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Copilot can't use this path to Deckhand's installation."))
    };
    Ok((at(cli)?, at(plugin)?))
}

fn uuid(id: &ConversationId) -> Result<&str, Refusal> {
    let name = id.local.as_str();
    if id.machine.is_none() && name.len() == 36 && name.bytes().enumerate().all(|(i, b)| if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() }) {
        Ok(name)
    } else {
        Err(Refusal::new(ErrorCode::BadArguments, "This isn't a Copilot session id."))
    }
}
