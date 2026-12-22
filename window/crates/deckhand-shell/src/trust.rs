//! Who a script is, and so what it may do.

use deckhand_kit::ActionSpec;
use serde_json::{Value, json};

/// The three kinds of script the window runs, each in QuickJS contexts of its own.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Trust {
    /// `window/defaults`, shipped with the app: one context for all its panels.
    Bundled,
    /// The user's own files, with the same authority: one context for all of them.
    User,
    /// A third party's, by its mod id: a context per mod, and only its own `mod.action`.
    Mod(String),
}

impl Trust {
    pub fn origin(&self) -> Origin {
        match self {
            Self::Bundled => Origin::Bundled,
            Self::User => Origin::UserOverride,
            Self::Mod(id) => Origin::Mod(id.clone()),
        }
    }

    pub fn is_mod(&self) -> bool {
        matches!(self, Self::Mod(_))
    }
}

/// Where something on screen comes from, as the host knows it: never what a script says of itself.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Origin {
    Bundled,
    UserOverride,
    Mod(String),
}

/// What a script asks of the core. A mod's can only be [`Request::ModAction`] with its own id:
/// [`gate`] is the one place that makes one.
#[derive(Clone, PartialEq, Debug)]
pub enum Request {
    /// To send as the user's (`.UI`).
    Ui { origin: Origin, command: Value },
    /// To send as `mod.action`, which the core runs under that mod's token.
    ModAction { mod_id: String, action_id: String },
}

impl Request {
    /// Whose script asks.
    pub fn origin(&self) -> Origin {
        match self {
            Self::Ui { origin, .. } => origin.clone(),
            Self::ModAction { mod_id, .. } => Origin::Mod(mod_id.clone()),
        }
    }

    /// The command, as it goes on the wire.
    pub fn command(&self) -> Value {
        match self {
            Self::Ui { command, .. } => command.clone(),
            Self::ModAction { mod_id, action_id } => json!({ "type": "mod.action", "mod_id": mod_id, "action_id": action_id }),
        }
    }
}

/// What a script called.
pub(crate) enum Call<'a> {
    Command(&'a Value),
    Action { mod_id: Option<&'a str>, action_id: &'a str },
}

/// The authority check: what `trust` may ask of the core, or why not.
pub(crate) fn gate(trust: &Trust, call: Call) -> Result<Request, String> {
    match (trust, call) {
        (Trust::Bundled | Trust::User, Call::Command(command)) => {
            if command.get("type").and_then(Value::as_str).is_none_or(str::is_empty) {
                return Err("command({type, ...}) needs a type".into());
            }
            Ok(Request::Ui { origin: trust.origin(), command: command.clone() })
        }
        (Trust::Mod(id), Call::Command(command)) => {
            let what = command.get("type").and_then(Value::as_str).unwrap_or("command");
            Err(format!("the mod {id} may not send `{what}`: a mod's interface can only run its own actions, with action(id)"))
        }
        (Trust::Mod(id), Call::Action { mod_id, action_id }) => {
            if mod_id.is_some_and(|other| other != id) {
                return Err(format!("the mod {id} may not run an action of the mod {}", mod_id.unwrap_or_default()));
            }
            if action_id.is_empty() {
                return Err("action(id) needs an id".into());
            }
            Ok(Request::ModAction { mod_id: id.clone(), action_id: action_id.into() })
        }
        (_, Call::Action { .. }) => Err("action(id) is a mod's; a panel sends command({type: \"mod.action\", mod_id, action_id})".into()),
    }
}

/// An entry of `ACTIONS` a script asks the window to run.
pub(crate) fn gate_run(trust: &Trust, id: &str) -> Result<&'static ActionSpec, String> {
    if let Trust::Mod(own) = trust {
        return Err(format!("the mod {own} may not run the window's action `{id}`"));
    }
    deckhand_kit::action(id).ok_or_else(|| format!("there is no action `{id}`"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mod_can_only_ever_make_its_own_mod_action() {
        let own = Trust::Mod("tidy".into());
        let commands = [json!({"type": "close_session"}), json!({"type": "mod.action", "mod_id": "tidy", "action_id": "x"}), json!({"type": "mod.tidy.x"}), json!({}), json!("quit"), Value::Null];
        for command in &commands {
            assert!(gate(&own, Call::Command(command)).unwrap_err().contains("tidy"), "{command}");
        }
        for (mod_id, ok) in [(None, true), (Some("tidy"), true), (Some("other"), false), (Some(""), false), (Some("Tidy"), false)] {
            let made = gate(&own, Call::Action { mod_id, action_id: "refresh" });
            assert_eq!(made.is_ok(), ok, "{mod_id:?}");
            if let Ok(made) = made {
                assert_eq!(made.command(), json!({"type": "mod.action", "mod_id": "tidy", "action_id": "refresh"}));
            }
        }
        assert!(gate(&own, Call::Action { mod_id: None, action_id: "" }).is_err());
        assert!(gate_run(&own, "palette").is_err());
    }

    #[test]
    fn a_panel_sends_as_the_user_and_keeps_its_origin() {
        let command = json!({"type": "close_session", "session": 3});
        for trust in [Trust::Bundled, Trust::User] {
            assert_eq!(gate(&trust, Call::Command(&command)), Ok(Request::Ui { origin: trust.origin(), command: command.clone() }));
            assert!(gate(&trust, Call::Command(&json!({"session": 3}))).is_err());
            assert!(gate(&trust, Call::Action { mod_id: Some("tidy"), action_id: "x" }).is_err());
            assert_eq!(gate_run(&trust, "palette").unwrap().id, "palette");
            assert!(gate_run(&trust, "no_such").is_err());
        }
    }
}
