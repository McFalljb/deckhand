//! Antigravity's interactive terminal and its separate, holder-owned ACP chat. Neither attaches to the other.
mod installer;
mod native;
#[cfg(test)]
mod proofs;

use crate::{
    acp,
    engine::{
        Cx, On,
        io::{
            Outside,
            files::{Files, Kind, Last},
        },
        on,
    },
    harness::{self, Can, Cans, Do, Facts, Folder, Found, Harness, Installs, Keeps, Own, Ready, Retained, Started, Talk, Way, Which, Wish},
    model::{Model, place::Place},
};
use deckhand_protocol::{
    activity::{Reporter, Seen},
    agent::{Confinement, Fact, WaitsFor},
    error::{ErrorCode, Refusal},
    id::AgentId,
    version::Release,
    which::OrAll,
};
use std::time::Duration;

pub struct Antigravity;
pub(super) use native::{due, hear, next};
const FLOOR: Release = Release { major: 1, minor: 5, patch: 1 };
const TYPE: Can = Can::No("Type in Antigravity's terminal. Deckhand can't attach its chat to the terminal.");
const CHAT: Cans = Cans {
    goes_on: Can::Yes,
    copies: Can::Yes,
    first_prompt: Can::NotYet("Waiting for Antigravity to confirm its session."),
    model: Can::Yes,
    thinking: Can::No("Antigravity's chat can't choose an effort."),
    prompt: Can::Yes,
    interrupt: Can::Yes,
    reload: Can::No("Restart Antigravity to reload."),
    rename: Can::No("Rename this conversation in Antigravity."),
    switch: Can::No("Restart Antigravity to change its model."),
};
const FACTS: Facts = Facts {
    harness: "antigravity",
    name: "Antigravity",
    program: "agy",
    home: ".gemini",
    home_var: None,
    installs: &Installs { folders: &[Folder { var: None, at: &[".local/bin"], inside: "", keeps: Keeps::Programs }], npm: None, called: &["agy", "antigravity-cli"], versions: None },
    accounts: Some(&harness::ANTIGRAVITYS_ACCOUNTS),
    flags: &harness::ANTIGRAVITYS_FLAGS,
    types: None,
    ways: &[
        Way {
            terminal: true,
            reporter: Reporter::Hooks,
            from: FLOOR,
            can: Cans {
                goes_on: Can::No("Antigravity can't verify a terminal's previous conversation."),
                copies: Can::No("Only an Antigravity chat can fork."),
                first_prompt: TYPE,
                prompt: TYPE,
                thinking: Can::Yes,
                interrupt: Can::No("Press Esc in Antigravity's terminal."),
                ..CHAT
            },
        },
        Way { terminal: false, reporter: Reporter::Hooks, from: FLOOR, can: CHAT },
    ],
};
fn cli(data: &Place, installed: Option<&str>) -> Result<Place, Refusal> {
    let file = if cfg!(target_os = "macos") { "Deckhand Core.app/Contents/MacOS/deckhand" } else { "deckhand" };
    data.inside(&format!("v2/core/{}/{file}", installed.unwrap_or("chosen/current")))
        .filter(|p| p.path().to_str().is_some_and(|s| !s.contains(char::is_control)))
        .ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Antigravity can't use this path to Deckhand."))
}
impl Harness for Antigravity {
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
            isolation_note: Some("Sets DECKHAND_AGY_MANAGED_ONLY=1 without modifying ~/.gemini/; stages Deckhand skills, subagents, and instructions for delivery."),
            instructions: &["AGENTS.md", "GEMINI.md"],
            library: LIB,
        }
    }
    fn check_installation(&self, files: &mut dyn Files, data: &Place, installed: Option<&str>) -> Result<(), Refusal> {
        let file = files.at(&cli(data, installed)?, Last::Itself)?;
        if !file.is.is_some_and(|it| it.kind == Kind::File && it.mode & 0o111 != 0 && it.size > 0) {
            return Err(Refusal::new(ErrorCode::NotInstalled, "Antigravity needs Deckhand's installed CLI."));
        }
        Ok(())
    }
    fn plan(&self, ready: &Ready<'_>) -> Result<Own, Refusal> {
        if !ready.shell || ready.tools.is_some_and(|t| t.only.is_some() || !t.without.is_empty() || matches!(t.servers, Some(OrAll::This(_)))) {
            return Err(Refusal::new(ErrorCode::CantNarrow, "Antigravity can't enforce this tool restriction."));
        }
        if ready.wish.unwatched {
            return Err(Refusal::new(ErrorCode::Unsupported, "Antigravity's unattended operation hasn't been verified."));
        }
        let home = &ready.account.ok_or_else(harness::another_account)?.folder;
        let mut args: Vec<String> = if ready.way.terminal {
            vec!["--gemini_dir".into(), home.clone().into(), "--app_data_dir".into()]
        } else {
            vec!["acp".into(), "--gemini-dir".into(), home.clone().into(), "--app-data-dir".into()]
        };
        args.push("antigravity-acp".into());
        if ready.way.terminal {
            for (key, value) in [("--model", &ready.applied.model), ("--effort", &ready.applied.thinking)] {
                if let Some((value, _)) = value {
                    if value.as_str().starts_with('-') || value.as_str().trim().is_empty() {
                        return Err(Refusal::new(ErrorCode::BadArguments, format!("Expected a value for {key}.")));
                    }
                    args.extend([key.into(), value.as_str().into()]);
                }
            }
            args.extend(ready.wish.chosen.flags.iter().cloned());
        } else if !ready.wish.chosen.flags.is_empty() {
            return Err(Refusal::new(ErrorCode::Unsupported, "Antigravity's terminal flags aren't supported in chat."));
        }
        let sets = [("DECKHAND_CLI".into(), Some(cli(ready.data, ready.installed)?.into()))].into();
        Ok(Own { args, sets, conversation: None, confinement: Confinement::NotKnown, shell: true })
    }
    fn plan_with_library(&self, ready: &Ready<'_>, _: &harness::LaunchInputs<'_>) -> Result<Own, Refusal> {
        self.plan(ready)?;
        // The exporter always produces a plugin. Neither ACP's MCP server list nor the shared account mounts one.
        Err(Refusal::new(ErrorCode::Unsupported, "Antigravity cannot mount a staged library plugin for this session."))
    }
    fn find(&self, _: &mut dyn Outside, _: &Place, _: Which<'_>) -> Found {
        Found { them: vec![], whole: Err(Refusal::new(ErrorCode::Unsupported, "Antigravity doesn't expose verified answers for chats outside Deckhand.")) }
    }
    fn retained(&self, model: &Model, wish: &Wish, home: &Place) -> Result<Option<Retained>, Refusal> {
        let id = match &wish.talk {
            Talk::New => return Ok(None),
            Talk::GoesOn { conversation, .. } | Talk::CopyOf(conversation) => conversation,
        };
        if wish.size.is_some() || id.machine.is_some() {
            return Err(Refusal::new(ErrorCode::Unsupported, "Antigravity can only verify a local chat on its own channel."));
        }
        let kept = native::parent(model, id.local.as_str(), home, None)?;
        if wish.folder != kept.folder {
            return Err(Refusal::new(ErrorCode::Gone, "Open this Antigravity chat in its original folder."));
        }
        Ok(Some(kept))
    }
    fn open_for(&self, cx: &mut Cx<'_>, agent: AgentId, it: &Started, opening: harness::Opening<'_>) -> Result<(), Refusal> {
        if it.terminal {
            let until = cx.now().mono.after(Duration::from_secs(3));
            cx.model[super::Agents].signing_in.insert(it.child, super::Startup { agent, until, latest: 0, auth: None });
            return Ok(());
        }
        native::open(cx, agent, it, opening.talk, opening.parent)
    }
    fn ready(&self, model: &Model, agent: AgentId, what: &Do) -> Can {
        native::ready(model, agent, what)
    }
    fn act(&self, cx: &mut Cx<'_>, agent: AgentId, what: Do) -> Result<On<()>, Refusal> {
        let it = harness::started(cx.model, agent).ok_or_else(harness::another_account)?;
        let child = it.child;
        let interrupt = matches!(what, Do::Interrupt);
        match what {
            Do::Prompt(text) => {
                let selection = acp::channel(cx.model, child).and_then(|c| c.antigravity.as_ref()).ok_or_else(harness::another_account)?;
                let guard =
                    acp::SendGuard { expected_session: it.conversation.as_ref().map(|id| id.local.as_str().into()), expected_mode: Some("default".into()), expected_model: selection.model.clone() };
                acp::send_prompt(cx, child, text.as_str(), guard)?;
            }
            Do::Interrupt => acp::cancel_turn(cx, child)?,
            _ => return Err(Refusal::new(ErrorCode::Unsupported, "Use Antigravity for this.")),
        }
        let turn = acp::channel(cx.model, child).and_then(|ch| ch.turn.as_ref()).ok_or_else(|| Refusal::new(ErrorCode::Interrupted, "Antigravity stopped."))?;
        Ok(on::end_of(&acp::Antigravity::receipt(child, turn.seq, interrupt), Duration::from_secs(30)))
    }
}

/// The terminal briefly reports an auth prompt even when the user is signed in.
pub struct AuthAtStart;
impl crate::activity::Hooks for AuthAtStart {
    fn prepare(&self, model: &Model, child: deckhand_holder_wire::ChildKey, current: &mut deckhand_protocol::activity::Activity, seen: &mut Seen) -> Option<deckhand_protocol::activity::Screen> {
        if current.harness().as_str() == FACTS.harness
            && model[super::Agents].signing_in.get(&child).is_some()
            && harness::started(model, current.agent()).is_some_and(|it| it.terminal && it.child == child)
        {
            seen.facts.retain(|fact| !matches!(fact, Fact::DialogOpened(dialog) if dialog.waits_for==Some(WaitsFor::SignIn)));
        }
        None
    }
    fn accepted(&self, cx: &mut Cx<'_>, agent: AgentId, child: deckhand_holder_wire::ChildKey, seen: &Seen) {
        let now = cx.now().mono.0;
        let Some(start) = cx.model[super::Agents].signing_in.change(&child) else { return };
        let at = seen.began.map_or(now, |began| began.get().min(now));
        if start.agent != agent || at < start.latest {
            return;
        }
        if seen.conversation.is_some() {
            start.auth = None;
            start.latest = at;
        }
        for fact in &seen.facts {
            match fact {
                Fact::DialogOpened(dialog) if dialog.waits_for == Some(WaitsFor::SignIn) => {
                    start.auth = Some(Seen { began: seen.began, conversation: None, facts: vec![fact.clone()] });
                }
                Fact::Now(_) | Fact::TurnBegan(_) | Fact::TurnEnded(_) | Fact::DialogOpened(_) | Fact::DialogClosed(_) => start.auth = None,
                _ => continue,
            }
            start.latest = at;
        }
    }
}
