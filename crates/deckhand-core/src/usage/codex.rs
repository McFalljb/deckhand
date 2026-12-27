//! What Codex says of an account's limits: `codex app-server`, a JSON line for each message. Codex itself asks for them, with its own
//! sign-in. Nobody here reads that, and no prompt is sent.

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    view::{NoPlanLimits, NothingMore, PaidBy, UsageState},
};
use serde_json::{Map, Value, json};

use super::limits::{Answer, Limit, Next, Talk, from_seconds, percent, said};
use crate::model::place::{Place, Words};

type Object = Map<String, Value>;

/// The two sentences in which Codex says that there is no plan, and nobody. Everything else is an error, and what was known stays.
const API_KEY: &str = "chatgpt authentication required to read rate limits";
const NOBODY: &str = "codex account authentication required to read rate limits";
/// Longer than a year isn't a window.
const MINUTES_MAX: f64 = 366.0 * 24.0 * 60.0;

/// One conversation, about the account in this home.
#[derive(Debug)]
pub struct Codex {
    /// As the account has it, and where that really is.
    home: [Place; 2],
    /// It is the one that Codex takes by itself, so it needn't say which it took.
    is_default: bool,
    is_asked: bool,
}
impl Codex {
    pub fn new(home: Place, real: Place, is_default: bool) -> Self {
        Self { home: [home, real], is_default, is_asked: false }
    }
    /// **Numbers of another account are worse than none:** a login profile can set another home.
    fn confirms(&self, reply: &Object) -> Result<(), Refusal> {
        if reply.contains_key("error") {
            return Err(cant("Codex refused to begin."));
        }
        let result = reply.get("result").and_then(Value::as_object).ok_or_else(|| cant("Codex's first answer says nothing."))?;
        match result.get("codexHome").and_then(Value::as_str).filter(|home| !home.is_empty()) {
            None if self.is_default => Ok(()),
            None => Err(cant("Codex doesn't say which account it read.")),
            Some(home) if Place::new(home).is_ok_and(|home| self.home.contains(&home)) => Ok(()),
            Some(_) => Err(cant("Codex answered for another account.")),
        }
    }
}
impl Talk for Codex {
    fn begins(&self) -> String {
        json!({ "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "deckhand", "version": env!("CARGO_PKG_VERSION") } } }).to_string()
    }
    fn hears(&mut self, line: &[u8]) -> Next {
        // (anything else is news of Codex's own, or what a login profile printed)
        let Some(Value::Object(reply)) = serde_json::from_slice(line).ok().filter(|it: &Value| it.get("method").is_none()) else { return Next::Waits };
        match reply.get("id").and_then(Value::as_u64) {
            Some(1) if !self.is_asked => match self.confirms(&reply) {
                Ok(()) => {
                    self.is_asked = true;
                    let read = json!({ "id": 2, "method": "account/rateLimits/read", "params": { "excludeResetCreditDetails": true } });
                    Next::Says(vec![json!({ "method": "initialized" }).to_string(), read.to_string()])
                }
                Err(why) => Next::Is(Err(why)),
            },
            Some(2) if self.is_asked => Next::Is(answer(&reply)),
            _ => Next::Waits,
        }
    }
    fn ended(&self) -> Refusal {
        cant(if self.is_asked { "Codex ended before it answered." } else { "Codex ended without an answer. Is it installed, and new enough?" })
    }
}

fn answer(reply: &Object) -> Result<Answer, Refusal> {
    if let Some(error) = reply.get("error") {
        let message = error.get("message").and_then(Value::as_str).unwrap_or_default();
        return match message.trim().to_lowercase().as_str() {
            API_KEY => Ok(Answer::is(UsageState::NoLimits(NoPlanLimits { paid_by: PaidBy::ApiKey }))),
            NOBODY => Ok(Answer::is(UsageState::SignedOut(NothingMore {}))),
            "" => Err(cant("Codex refused to say its limits.")),
            _ => Err(cant(message)),
        };
    }
    let result = reply.get("result").and_then(Value::as_object).ok_or_else(|| cant("Codex's answer says nothing."))?;
    let object = |of: &Object, key: &str| of.get(key).and_then(Value::as_object).cloned();
    let text = |of: &Object, key: &str| of.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let main = object(result, "rateLimits").unwrap_or_default();
    let mut it = Answer::is(UsageState::Read(NothingMore {}));
    it.limits = windows(&main, None);
    it.plan = said(&text(&main, "planType"));
    it.is_reached = !text(&main, "rateLimitReachedType").is_empty();
    it.credits = object(&main, "credits").and_then(|credits| {
        let is = |key: &str| credits.get(key).and_then(Value::as_bool);
        let balance = said(&text(&credits, "balance"));
        if is("unlimited") == Some(true) { said("unlimited") } else { balance.or_else(|| said("none").filter(|_| is("hasCredits") == Some(false))) }
    });
    // (each a model's own, or another part's)
    let main_id = Some(text(&main, "limitId")).filter(|id| !id.is_empty()).unwrap_or_else(|| "codex".into());
    for (id, of) in object(result, "rateLimitsByLimitId").unwrap_or_default().iter().filter(|(id, _)| **id != main_id) {
        let Some(of) = of.as_object() else { continue };
        let name = said(&text(of, "limitName")).or_else(|| said(id));
        it.limits.extend(windows(of, name).into_iter().filter(|limit| limit.name.is_some()));
    }
    it.account = Some(text(result, "accountId")).filter(|id| !id.is_empty()).map(|id| Words::new(&id));
    Ok(it)
}
fn windows(of: &Object, name: Option<deckhand_protocol::text::Line>) -> Vec<Limit> {
    let window = |key: &str| {
        let window = of.get(key)?.as_object()?;
        let number = |key: &str| window.get(key).and_then(Value::as_f64);
        let minutes = number("windowDurationMins").filter(|it| (1.0..=MINUTES_MAX).contains(it)).map(|it| it as u32);
        Some(Limit { name: name.clone(), percent: number("usedPercent").and_then(percent), resets: number("resetsAt").and_then(from_seconds), minutes })
    };
    ["primary", "secondary"].into_iter().filter_map(window).collect()
}
fn cant(why: &str) -> Refusal {
    Refusal::new(ErrorCode::ProgramFailed, why)
}
