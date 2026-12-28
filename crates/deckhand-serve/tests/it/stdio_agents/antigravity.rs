//! A question whose answer must cross a real core death and a holder reattachment exactly once.
use super::*;
use deckhand_core::engine::Cx;
use deckhand_protocol::error::Refusal;
const STREAM: &str = include_str!("../../../../deckhand-harness/src/harness/recorded/antigravity/server.jsonl");
const SCRIPT: &str = r##"#!/usr/bin/python3
import json,signal,sys
signal.alarm(8)
lines=open('lines').read().splitlines()
def read(): return json.loads(sys.stdin.readline())
def send(s): print(s,flush=True)
assert read()['method']=='initialize'
if sys.argv[0].endswith('broken'): send('{');sys.stdin.readline();sys.exit()
if sys.argv[0].endswith('early'): send(lines[-1]);sys.stdin.readline();sys.exit()
if sys.argv[0].endswith('large'): send('x'*(16<<20));sys.stdin.readline();sys.exit()
send(lines[0]); auth=read();assert auth['method']=='authenticate' and auth['params']['methodId']=='oauth-personal'
send(lines[1]);new=read();assert new['method']=='session/new' and new['params']['mcpServers'][0]['args']==['mcp','--profile','antigravity']
for s in lines[2:4]:send(s)
switch=read();assert switch['method']=='session/set_config_option' and switch['params']['configId']=='access' and switch['params']['value']=='default'
send(lines[4]);assert read()['method']=='session/prompt'
for s in lines[5:7]:send(s)
answer=read();assert answer['id']==5 and answer['result']['outcome']['optionId']=='no'
for s in lines[7:]:send(s)

"##;
#[test]
fn turn_survives_core_death_and_bad_peers_end_alone() {
    exercise("stdio_agents::antigravity::turn_survives_core_death_and_bad_peers_end_alone", STREAM, SCRIPT, true);
}
pub(super) fn observed(cx: &mut Cx<'_>, mode: &str) -> Result<bool, Refusal> {
    let channel = |n| acp::channel_of_agent(cx.model, AgentId::here(n)).unwrap();
    let ch = channel(1);
    if let Some(ask) = ch.server_requests.values().find_map(acp::PendingServerRequest::ask) {
        if mode == "first" {
            if (2..=4).any(|n| channel(n).error().is_none()) {
                return Ok(false);
            }
            assert!(matches!(channel(2).error(), Some(ChannelError::MalformedJson { .. })));
            assert!(matches!(channel(3).error(), Some(ChannelError::UnexpectedResponse { .. })));
            assert!(matches!(channel(4).error(), Some(ChannelError::LineTooLong { .. })));
            assert!(ch.turn.is_some());
            return Ok(true);
        }
        acp::decline_permission(cx, ask)?;
    } else if mode == "again"
        && let Some((ActivityState::Exited(done), _)) = activity::does(cx.model, AgentId::here(1))
    {
        assert!(matches!(done.outcome, Outcome::Done(_)), "{:?}", done.outcome);
        assert_eq!(serde_json::to_string(&ch.chat).unwrap().matches("Done.").count(), 1);
        assert_eq!(ch.next_turn_seq, 2);
        return Ok(true);
    }
    Ok(false)
}
