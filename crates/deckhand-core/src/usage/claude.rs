//! What Claude Code says of an account's limits when it is asked in the background: `claude` without a terminal, in the control protocol
//! of its SDK. Claude Code itself asks for them, with its own sign-in. Nobody here reads that, and no prompt is sent, so no model runs.

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    view::{NoPlanLimits, NothingMore, PaidBy, UsageState},
};
use serde_json::{Map, Value, json};

use super::limits::{Answer, FIVE_HOURS, Limit, Next, Talk, WEEK, from_seconds, is_main_full, percent, said};

type Object = Map<String, Value>;

/// What it is started with, beside its account: none of the user's hooks or servers runs, and no session is kept. Where the company of the
/// user manages the servers (`managed-mcp.json`), Claude Code refuses the last ones: `SERVERS`.
pub const FLAGS: [&str; 9] = ["--print", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--no-session-persistence", "--settings", r#"{"disableAllHooks":true}"#];
pub const SERVERS: [&str; 3] = ["--strict-mcp-config", "--mcp-config", r#"{"mcpServers":{}}"#];
/// A look installs nothing, and connects to nothing else.
pub const ENVIRONMENT: [(&str, &str); 5] = [
    ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
    ("CLAUDE_CODE_AUTO_CONNECT_IDE", "0"),
    ("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL", "1"),
    ("DISABLE_AUTOUPDATER", "1"),
    ("CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL", "1"),
];
const BEGINS: &str = "deckhand-usage-1";
const READS: &str = "deckhand-usage-2";

/// One conversation. It holds what the first answer says of the sign-in.
#[derive(Debug, Default)]
pub struct Claude {
    account: Option<Object>,
}
impl Talk for Claude {
    fn begins(&self) -> String {
        json!({ "type": "control_request", "request_id": BEGINS, "request": { "subtype": "initialize" } }).to_string()
    }
    fn hears(&mut self, line: &[u8]) -> Next {
        // (anything else is a message of its own, or what a login profile printed)
        let Some(Value::Object(said)) = serde_json::from_slice(line).ok() else { return Next::Waits };
        let response = said.get("response").and_then(Value::as_object).filter(|_| said.get("type").and_then(Value::as_str) == Some("control_response"));
        let Some(response) = response else { return Next::Waits };
        let reply = || match text(response, "subtype") {
            Some("error") => Err(cant(text(response, "error").filter(|why| !why.is_empty()).unwrap_or("Claude Code refused to answer."))),
            _ => Ok(object(response, "response")),
        };
        match (text(response, "request_id"), &self.account) {
            (Some(BEGINS), None) => match reply() {
                Ok(first) => {
                    self.account = Some(first.and_then(|first| object(first, "account")).cloned().unwrap_or_default());
                    let read = json!({ "type": "control_request", "request_id": READS, "request": { "subtype": "get_usage", "skip_behaviors": true } });
                    Next::Says(vec![read.to_string()])
                }
                Err(why) => Next::Is(Err(why)),
            },
            (Some(READS), Some(account)) => Next::Is(reply().and_then(|usage| answer(account, usage.ok_or_else(|| cant("Claude Code's answer says nothing."))?))),
            _ => Next::Waits,
        }
    }
    fn ended(&self) -> Refusal {
        cant(if self.account.is_some() { "Claude Code ended before it answered." } else { "Claude Code ended without an answer. Is it installed, and new enough?" })
    }
}

/// It is read loosely: Claude Code calls this answer an experiment. What isn't there, or is another way, wasn't said.
fn answer(account: &Object, usage: &Object) -> Result<Answer, Refusal> {
    let plan = text(usage, "subscription_type").and_then(said);
    let is_there = usage.get("rate_limits_available").and_then(Value::as_bool) == Some(true);
    let Some(limits) = object(usage, "rate_limits").filter(|_| is_there) else {
        return Ok(Answer { plan: plan.clone(), ..Answer::is(without_limits(account, plan.is_some())?) });
    };
    let mut it = Answer { plan, ..Answer::is(UsageState::Read(NothingMore {})) };
    let window = |of: Option<&Object>, name: Option<&str>, minutes: u32| {
        let of = of?;
        let resets = text(of, "resets_at").and_then(|at| at.parse::<jiff::Timestamp>().ok()).and_then(|at| from_seconds(at.as_second() as f64));
        let limit = Limit { name: name.and_then(said), percent: number(of, "utilization").and_then(percent), resets, minutes: Some(minutes) };
        (limit.percent.is_some() || limit.resets.is_some()).then_some(limit)
    };
    let of_all = [("five_hour", FIVE_HOURS), ("seven_day", WEEK)];
    it.limits.extend(of_all.into_iter().filter_map(|(key, minutes)| window(object(limits, key), None, minutes)));
    let of_one = [("seven_day_opus", "Opus"), ("seven_day_sonnet", "Sonnet"), ("seven_day_oauth_apps", "OAuth apps")];
    it.limits.extend(of_one.into_iter().filter_map(|(key, name)| window(object(limits, key), Some(name), WEEK)));
    let scoped = limits.get("model_scoped").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object);
    it.limits.extend(scoped.filter_map(|of| window(Some(of), Some(text(of, "display_name").filter(|name| said(name).is_some())?), WEEK)));
    it.credits = object(limits, "extra_usage").filter(|extra| extra.get("is_enabled").and_then(Value::as_bool) == Some(true)).and_then(extra);
    // (it says so in no other way. One model's limit isn't the account's.)
    it.is_reached = is_main_full(&it.limits);
    Ok(it)
}
/// What is used besides the plan, by its share: the numbers have no currency.
fn extra(of: &Object) -> Option<deckhand_protocol::text::Line> {
    let share = match (number(of, "used_credits"), number(of, "monthly_limit")) {
        (Some(used), Some(limit)) if used >= 0.0 && limit > 0.0 => percent(used / limit * 100.0),
        _ => number(of, "utilization").and_then(percent),
    };
    said(&share.map_or("extra usage on".into(), |share| format!("extra usage {share:.0}% of its monthly limit")))
}
/// Why there are none, by the words that the first answer has for the sign-in. (Its address and its company are in there, too: not here.)
fn without_limits(account: &Object, has_plan: bool) -> Result<UsageState, Refusal> {
    let is_said = |key: &str| text(account, key).is_some_and(|it| !it.is_empty());
    let paid_by = match text(account, "apiProvider").unwrap_or_default() {
        "" | "firstParty" if is_said("apiKeySource") => PaidBy::ApiKey,
        "" | "firstParty" if has_plan || is_said("subscriptionType") => return Err(cant("Claude Code could not read this plan's limits.")),
        // (a token of its own, as in CLAUDE_CODE_OAUTH_TOKEN)
        "" | "firstParty" if is_said("tokenSource") => PaidBy::Other,
        "" | "firstParty" => return Ok(UsageState::SignedOut(NothingMore {})),
        "bedrock" => PaidBy::Bedrock,
        "vertex" => PaidBy::Vertex,
        "foundry" => PaidBy::Foundry,
        "gateway" => PaidBy::Gateway,
        _ => PaidBy::Other,
    };
    Ok(UsageState::NoLimits(NoPlanLimits { paid_by }))
}

fn text<'a>(of: &'a Object, key: &str) -> Option<&'a str> {
    of.get(key)?.as_str()
}
fn object<'a>(of: &'a Object, key: &str) -> Option<&'a Object> {
    of.get(key)?.as_object()
}
fn number(of: &Object, key: &str) -> Option<f64> {
    of.get(key)?.as_f64()
}
fn cant(why: &str) -> Refusal {
    Refusal::new(ErrorCode::ProgramFailed, why)
}
