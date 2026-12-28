//! A terminal start. Only the lookup worker reads the packaged integration and the status line settings.

use super::{disk, history, lists, mode};
use crate::{
    engine::{
        Cx, On,
        io::{
            Outside,
            files::{Files, Kind, Last, Over},
        },
    },
    harness::{self, Can, Cans, Facts, Harness, Preparation, Prepared, Talk},
    launch,
    model::{Model, place::Place},
    usage::{self, StatusLine, WhyTheirs},
};
use deckhand_files::parsers::frontmatter;
use deckhand_protocol::{
    activity::Reporter,
    agent::Confinement,
    command::agents::OfferKind,
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId},
    text::Line,
    version::Release,
};
use std::time::Duration;

pub(crate) struct Code;
static FACTS: Facts = Facts {
    harness: "claude",
    name: "Claude Code",
    program: "claude",
    home: ".claude",
    home_var: None,
    installs: &harness::Installs {
        folders: &[harness::Folder { var: None, at: &[".local/bin", ".claude/local"], inside: "", keeps: harness::Keeps::Programs }],
        npm: Some("@anthropic-ai/claude-code"),
        called: &["claude-code", "claude-code@latest"],
        versions: Some("/claude/versions/"),
    },
    flags: &harness::CLAUDES_FLAGS,
    accounts: Some(&harness::CLAUDES_ACCOUNTS),
    types: Some(&harness::Types {
        commands: &['!', '/', '#', '&'],
        words: &[("@", Some(&['/', '~', '.']))],
        paste: ["\x1b[200~", "\x1b[201~"],
        enter: "\r",
        rests: Duration::from_millis(80),
        begins_silent: false,
    }),
    ways: &[harness::Way {
        terminal: true,
        from: Release { major: 0, minor: 0, patch: 0 },
        reporter: Reporter::Hooks,
        can: Cans {
            goes_on: Can::Yes,
            copies: Can::Yes,
            first_prompt: Can::NotYet("Claude Code takes a prompt once it is ready."),
            model: Can::Yes,
            thinking: Can::Yes,
            prompt: Can::Yes,
            interrupt: Can::No("Interrupt Claude Code in its terminal."),
            reload: Can::No("Restart Claude Code to read its settings again."),
            rename: Can::No("Rename the conversation in history."),
            switch: Can::No("Choose a model when resuming Claude Code."),
        },
    }],
};

impl Harness for Code {
    fn facts(&self) -> &'static Facts {
        &FACTS
    }
    fn capabilities(&self) -> harness::Capabilities {
        use deckhand_protocol::command::agents::{Applies, Support};
        use harness::LibraryCap;
        const DELIVER: &[&str] = &["read", "deliver"];
        const LIB: &[LibraryCap] = &[
            LibraryCap { kind: "instructions", can: DELIVER, applies: Applies::OnRestart, managed_elsewhere: false, note: None },
            LibraryCap { kind: "skills", can: DELIVER, applies: Applies::OnRestart, managed_elsewhere: false, note: None },
            LibraryCap { kind: "prompts", can: DELIVER, applies: Applies::OnRestart, managed_elsewhere: false, note: None },
            LibraryCap { kind: "agents", can: DELIVER, applies: Applies::OnRestart, managed_elsewhere: false, note: None },
        ];
        harness::Capabilities {
            isolation: Support::Yes,
            isolation_note: Some("Uses --setting-sources project,local, disables claude.ai MCP connectors, and enables --strict-mcp-config unless enterprise managed-mcp.json exists."),
            instructions: &["CLAUDE.md", "CLAUDE.local.md", ".claude/CLAUDE.md"],
            library: LIB,
        }
    }
    fn fresh_permissions(&self) -> bool {
        true
    }
    fn has(&self) -> harness::Has<'static> {
        lists::has()
    }
    fn lists(&self, outside: &mut dyn Outside, home: &Place) -> Result<harness::Lists, Refusal> {
        lists::lists(outside, home)
    }
    fn find(&self, outside: &mut dyn Outside, home: &Place, which: harness::Which<'_>) -> harness::Found {
        disk::find(outside, home, which)
    }
    fn needs(&self, model: &Model, agent: AgentId, offer: OfferKind) -> Option<bool> {
        history::needs(model, agent, offer)
    }
    fn preparation(&self, model: &Model, flags: &[String]) -> Option<Preparation> {
        let setup = model.engine.setup();
        let installation = setup.installed.as_ref().and_then(|it| setup.data.inside("v2/core")?.inside(it.as_str()));
        let status_line = usage::has_status_line(model, &"claude".parse().expect("a harness"));
        let restricted = launch::users_have(model, "CLAUDE_CODE_RESTRICTED").is_some_and(|it| matches!(it.trim().to_ascii_lowercase().as_str(), "1" | "yes" | "true" | "on"));
        Some(Preparation { flags: flags.to_vec(), installation, status_line, restricted })
    }
    fn prepare(&self, outside: &mut dyn Outside, home: &Place, folder: &Place, options: &Preparation) -> Prepared {
        let mut it = Prepared { flags: options.flags.clone(), permission_mode: mode::launch(&options.flags), ..Prepared::default() };
        let files = outside.files();
        let (cli, plugin, managed) = if cfg!(target_os = "macos") {
            ("Deckhand Core.app/Contents/MacOS/deckhand", "Deckhand Core.app/Contents/Resources/integrations/claude-code", "/Library/Application Support/ClaudeCode")
        } else {
            ("deckhand", "claude-code", "/etc/claude-code")
        };
        let at = |name| options.installation.as_ref()?.inside(name);
        let plugin = at(plugin).filter(|dir| dir.inside(".claude-plugin/plugin.json").and_then(|file| files.at(&file, Last::Itself).ok()?.is).is_some_and(|it| it.kind == Kind::File));
        if let Some(plugin) = plugin {
            it.flags.extend(["--plugin-dir".into(), plugin.clone().into()]);
            if !options.flags.iter().any(|it| it == "--agents" || it.starts_with("--agents=")) {
                let mut agents = serde_json::Map::new();
                for name in ["worker", "reviewer", "researcher", "simplifier"] {
                    let Some(file) = plugin.inside(&format!("agents/{name}.md")) else { continue };
                    let Ok(read) = files.read(&file, 16 << 10, Over::Refuse) else { continue };
                    if let Some(agent) = bundled(&read.bytes) {
                        agents.insert(name.into(), agent);
                    }
                }
                if !agents.is_empty() {
                    it.bundled_agents = Some(serde_json::Value::Object(agents).to_string());
                }
            }
        } else {
            it.warnings.push(Line::cleaned("The bundled Claude Code plugin is missing. Its hooks and tools won't be available."));
        }
        it.sets.insert(usage::USERS_FOOTER.into(), None);
        if !options.status_line {
            return it;
        }
        let Some(program) = at(cli).filter(|file| files.at(file, Last::Itself).ok().and_then(|it| it.is).is_some_and(|it| it.kind == Kind::File && it.mode & 0o111 != 0)) else {
            it.warnings.push(Line::cleaned("The Deckhand CLI is missing. Claude Code's status line was left alone."));
            return it;
        };
        let managed = Place::new(managed).expect("the system folder");
        let apply_footer = |files: &mut dyn Files, base: &Prepared, extra_sources: Option<&str>| -> Prepared {
            let mut out = base.clone();
            let mut probe = base.flags.clone();
            if let Some(sources) = extra_sources {
                probe.extend(["--setting-sources".into(), sources.into()]);
            }
            let tab = usage::ClaudeTab { flags: &probe, home, folder: Some(folder), program: &program, restricted: options.restricted.then_some("1"), managed: Some(&managed) };
            match usage::footer_at_start(files, &tab) {
                StatusLine::Ours { mut flags, users_own } => {
                    if let Some(sources) = extra_sources {
                        assert_eq!(&flags[flags.len() - 2..], ["--setting-sources", sources]);
                        flags.truncate(flags.len() - 2);
                    }
                    out.flags = flags;
                    out.sets.insert(usage::USERS_FOOTER.into(), Some(users_own));
                }
                StatusLine::Theirs(why) => out.warnings.push(Line::cleaned(match why {
                    WhyTheirs::Managed => "Managed Claude Code settings take precedence. The status line is unchanged.",
                    WhyTheirs::HooksOff => "Claude Code hooks are disabled. The status line is unchanged.",
                    WhyTheirs::OwnSettings => "Claude Code's --settings is a file, invalid or already sets a status line. It is unchanged.",
                    WhyTheirs::BadSources => "Claude Code's --setting-sources is invalid. The status line is unchanged.",
                })),
            }
            out
        };
        let mut prepared = apply_footer(files, &it, None);
        if !options.flags.iter().any(|f| f == "--setting-sources" || f.starts_with("--setting-sources=")) {
            let mut managed_only = apply_footer(files, &it, Some("project,local"));
            managed_only.bundled_agents = None;
            prepared.managed_only = Some(Box::new(managed_only));
        }
        prepared
    }
    fn plan(&self, ready: &harness::Ready<'_>) -> Result<harness::Own, Refusal> {
        let chosen = &ready.wish.chosen;
        let mut args = chosen.flags.clone();
        for (flag, value) in [("--model", &chosen.model), ("--effort", &chosen.thinking)] {
            if let Some(value) = value {
                args.extend([flag.into(), value.to_string()]);
            }
        }
        if let Some(tools) = ready.tools {
            if let Some(only) = &tools.only {
                args.extend(["--tools".into(), only.iter().cloned().collect::<Vec<_>>().join(",")]);
            }
            if !tools.without.is_empty() {
                args.extend(["--disallowedTools".into(), tools.without.iter().cloned().collect::<Vec<_>>().join(",")]);
            }
        }
        let conversation = match &ready.wish.talk {
            Talk::New => {
                args.extend(["--session-id".into(), ready.fresh.into()]);
                ConversationId::named(ready.fresh).ok()
            }
            talk => {
                let file = ready.conversation_file.ok_or_else(|| Refusal::new(ErrorCode::Gone, "No verified Claude Code transcript was found."))?;
                args.extend(["--resume".into(), file.clone().into()]);
                if matches!(talk, Talk::CopyOf(_)) {
                    args.push("--fork-session".into());
                }
                None
            }
        };
        // A tool list is not a sandbox. The harness gate refuses a start that requires one.
        Ok(harness::Own { args, sets: Default::default(), conversation, confinement: Confinement::None, shell: true })
    }
    fn plan_with_library(&self, ready: &harness::Ready<'_>, inputs: &harness::LaunchInputs<'_>) -> Result<harness::Own, Refusal> {
        let mut own = self.plan(ready)?;
        let mut agents = ready.wish.chosen.flags.iter().any(|a| a == "--agents" || a.starts_with("--agents="));
        let mut setting_sources = ready.wish.chosen.flags.iter().any(|a| a == "--setting-sources" || a.starts_with("--setting-sources="));
        let mut words = inputs.args.iter();
        while let Some(flag) = words.next() {
            let allowed = match flag.as_str() {
                "--plugin-dir" => words.next().is_some_and(|path| path == inputs.stage_dir.told().as_str()),
                // Only the exporter knows which global profiles qualify. Never combine them with a user's override.
                "--agents" if !agents => {
                    agents = true;
                    words.next().is_some_and(|value| value.len() <= 128 * 1024 && serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(value).is_ok())
                }
                "--setting-sources" if !setting_sources => {
                    setting_sources = true;
                    words.next().is_some_and(|v| v == "project,local")
                }
                "--strict-mcp-config" => words.next().is_some_and(|v| v == "--mcp-config") && words.next().is_some_and(|v| v == r#"{"mcpServers":{}}"#),
                _ => false,
            };
            if !allowed {
                return Err(Refusal::new(ErrorCode::BadArguments, "Invalid or conflicting staged Claude Code options."));
            }
        }
        own.sets.extend(inputs.environment(FACTS.harness)?);
        own.args.splice(ready.wish.chosen.flags.len()..ready.wish.chosen.flags.len(), inputs.args.iter().cloned());
        Ok(own)
    }
    fn act(&self, cx: &mut Cx<'_>, agent: AgentId, what: harness::Do) -> Result<On<()>, Refusal> {
        let harness::Do::Prompt(text) = what else { return Err(Refusal::new(ErrorCode::Unsupported, "Use Claude Code's terminal.")) };
        let held = harness::give(cx, agent, harness::Give { what: harness::What::Prompt(text), within: None })?;
        Ok(harness::until_taken(held, Duration::from_secs(30)))
    }
}

fn bundled(bytes: &[u8]) -> Option<serde_json::Value> {
    let frontmatter::Split::Closed { front, body, .. } = frontmatter::split(str::from_utf8(bytes).ok()?, frontmatter::BlankFirst::Block) else { return None };
    let fields = frontmatter::parse_flat(front).ok()?;
    let mut agent = serde_json::json!({"prompt":body.trim()});
    for (name, value) in fields {
        if let frontmatter::Value::Text(text) = value {
            match name.as_str() {
                "description" | "model" => agent[name] = text.into(),
                "tools" | "disallowedTools" => agent[name] = text.split(',').map(str::trim).collect::<Vec<_>>().into(),
                _ => {}
            }
        }
    }
    agent.get("description")?;
    Some(agent)
}
