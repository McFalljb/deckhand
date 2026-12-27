//! Shared test rig and proofs for the ACP client (`W4-B X1`).

pub(crate) mod framing;
pub(crate) mod permissions;
pub(crate) mod recovery;

use std::collections::BTreeMap;

use deckhand_holder_wire::{
    ChildKey,
    launch::Role,
    message::{Piece, ToCore},
};
use deckhand_protocol::{
    caller::Placement,
    id::{AgentId, AskId, SessionId, TabId},
    policy::Level,
};
use serde_json::{Value, json};

use super::*;
use crate::{
    activity,
    engine::testing::{Desk, holder},
    launch,
};

pub(super) struct AcpRig {
    pub desk: Desk,
    /// Tracks how many stdin bytes we already parsed per child so `take_stdin` only returns newly written lines.
    stdin_seen: BTreeMap<ChildKey, usize>,
    /// Highest `ToHolder::Confirm` offset observed per child for real-holder backpressure simulation.
    last_confirmed: BTreeMap<ChildKey, u64>,
}

impl AcpRig {
    pub fn new() -> Self {
        let mut desk = Desk::new();
        desk.does(|cx| {
            let mut vars = BTreeMap::new();
            vars.insert("HOME".into(), "/home/ada".into());
            vars.insert("PATH".into(), "/usr/bin:/bin".into());
            launch::users_environment(cx, vars);
        });
        desk.attaches();
        Self { desk, stdin_seen: BTreeMap::new(), last_confirmed: BTreeMap::new() }
    }

    /// Registers an agent + launches a `Role::Stdio` child in the scripted holder + opens its ACP channel.
    pub fn spawn(&mut self, n: u64, wire: WireMode, policy_cfg: PermissionPolicy) -> (AgentId, ChildKey) {
        let agent = AgentId::here(n);
        self.desk.may(n, Level::Free, None);
        let child = self
            .desk
            .tries(|cx| {
                let mut info = activity::testing::new(n);
                info.reporter = deckhand_protocol::activity::Reporter::Hooks;
                info.known.tab = Some(TabId::here(n));
                info.known.session = Some(SessionId::here(n));
                activity::comes(cx, agent, info);
                let plan = launch::LaunchPlan { spec: launch::testing::spec(), role: Role::Stdio, placement: Placement::Host, speaks: None };
                let child = launch::testing::launch(cx, &format!("child.agent-{n}"), plan)?;
                activity::began(cx, agent, child);
                open(cx, child, agent, wire, policy_cfg)?;
                Ok(child)
            })
            .expect("spawn stdio ACP agent");
        // Have holder process Spawn, start the child, and report its initial ChildRecord.
        self.desk.holder(|h| {
            let mut frames = h.reads_all();
            frames.push(h.starts(child));
            frames
        });
        // Confirm initial offset 0 so holder starts streaming stdout for this child.
        self.desk.holder(|h| h.reads_all());
        self.stdin_seen.insert(child, 0);
        (agent, child)
    }

    /// Performs initialize + session/new handshake so `child` is bound to `session_id` and ready for prompts.
    pub fn handshake(&mut self, child: ChildKey, session_id: &str) {
        let init_id = self.desk.tries(|cx| send_initialize(cx, child, &ClientInfo::default())).unwrap();
        let sent = self.take_stdin(child);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["method"], "initialize");
        self.push_stdout_json(
            child,
            &json!({
                "jsonrpc": "2.0",
                "id": init_id,
                "result": {
                    "protocolVersion": 2,
                    "agentInfo": { "name": "fake-acp", "version": "1.5.18" },
                    "agentCapabilities": { "sessionCapabilities": { "resume": {}, "fork": {} } }
                }
            }),
        );

        let new_id = self.desk.tries(|cx| send_session_new(cx, child, "/work/app", None)).unwrap();
        let sent = self.take_stdin(child);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["method"], "session/new");
        self.push_stdout_json(
            child,
            &json!({
                "jsonrpc": "2.0",
                "id": new_id,
                "result": {
                    "sessionId": session_id,
                    "modes": { "currentModeId": "code", "availableModes": [{ "id": "code" }, { "id": "plan" }] },
                    "configOptions": [{
                        "id": "model",
                        "category": "model",
                        "type": "select",
                        "currentValue": "model-a",
                        "options": [{ "value": "model-a" }, { "value": "model-b" }]
                    }]
                }
            }),
        );
    }

    /// Prints raw bytes from `child`'s stdout through the scripted holder into the core.
    pub fn push_stdout_raw(&mut self, child: ChildKey, bytes: &[u8]) {
        self.desk.holder(|h| {
            h.prints(child, bytes);
            let mut frames = h.reads_all();
            frames.extend(h.sends(child));
            frames
        });
        self.drain_path_checks();
    }

    /// Drains any pending ACP on-disk permission path checks (`CheckPermissionPaths`).
    pub fn drain_path_checks(&mut self) {
        while self.desk.is_at_work("CheckPermissionPaths") {
            self.desk.works("CheckPermissionPaths");
        }
    }

    /// Streams raw stdout bytes while strictly enforcing the real holder's `OUTPUT_HELD_MAX` (1 MiB)
    /// unconfirmed backpressure ceiling (`deckhand-holder/src/child.rs:317-329`).
    pub fn push_stdout_with_backpressure(&mut self, child: ChildKey, bytes: &[u8]) -> Result<(), &'static str> {
        let mut confirmed = self.last_confirmed.get(&child).copied().unwrap_or(0);
        let mut printed_len = self.desk.there.0.borrow().holder.printed(child).len() as u64;
        let mut pos = 0;
        while pos < bytes.len() {
            self.desk.holder(|h| {
                for &(k, off) in &h.confirms {
                    if k == child {
                        confirmed = confirmed.max(off);
                    }
                }
                h.reads_confirms()
            });
            let held = printed_len.saturating_sub(confirmed) as usize;
            let room = deckhand_holder_wire::limits::OUTPUT_HELD_MAX.saturating_sub(held);
            if room == 0 {
                self.last_confirmed.insert(child, confirmed);
                return Err("holder OUTPUT_HELD_MAX deadlock: core did not confirm bytes before 1 MiB ceiling");
            }
            let step = room.min(64 << 10).min(bytes.len() - pos);
            let chunk = &bytes[pos..pos + step];
            self.desk.holder(|h| {
                h.prints(child, chunk);
                let mut frames = h.reads_all();
                frames.extend(h.sends(child));
                frames
            });
            self.desk.holder(|h| {
                for &(k, off) in &h.confirms {
                    if k == child {
                        confirmed = confirmed.max(off);
                    }
                }
                h.reads_confirms()
            });
            self.drain_path_checks();
            printed_len += step as u64;
            pos += step;
        }
        self.last_confirmed.insert(child, confirmed);
        Ok(())
    }

    /// Prints one JSON line (with trailing `\n`) from `child`'s stdout.
    pub fn push_stdout_json(&mut self, child: ChildKey, value: &Value) {
        let mut line = serde_json::to_vec(value).unwrap();
        line.push(b'\n');
        self.push_stdout_raw(child, &line);
    }

    /// Injects raw stderr bytes at `offset` in `16 KiB` pieces via `ToCore::Errors`.
    pub fn push_stderr_raw(&mut self, child: ChildKey, offset: u64, bytes: &[u8]) {
        let mut cur = offset;
        for chunk in bytes.chunks(16 << 10) {
            self.desk.holder(|_| vec![holder::frame(&ToCore::Errors { key: child, piece: Piece { offset: cur, bytes: chunk } })]);
            cur += chunk.len() as u64;
        }
    }

    /// Lets pending disk path checks finish, lets the holder process pending stdin writes, and returns newly written JSON objects for `child`.
    pub fn take_stdin(&mut self, child: ChildKey) -> Vec<Value> {
        self.drain_path_checks();
        self.desk.holder(|h| {
            let mut frames = h.reads_all();
            frames.extend(h.reads_input(child, 1024 * 1024));
            frames
        });
        self.drain_path_checks();
        let seen = self.stdin_seen.entry(child).or_insert(0);
        let bytes = {
            let world = self.desk.there.0.borrow();
            let (typed, _) = world.holder.got(child);
            typed[*seen..].to_vec()
        };
        *seen += bytes.len();
        let text = String::from_utf8(bytes).expect("ACP stdin is UTF-8 JSONL");
        text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).expect("valid JSON line on stdin")).collect()
    }

    /// Returns the single currently open `AskId` (`Asking` phase) on `child`.
    pub fn only_ask(&self, child: ChildKey) -> AskId {
        let ch = channel(self.desk.model(), child).unwrap();
        let asks: Vec<AskId> = ch.server_requests.values().filter_map(PendingServerRequest::ask).collect();
        assert_eq!(asks.len(), 1, "expected 1 open Asking server request, got {:?}", ch.server_requests);
        asks[0]
    }
}
