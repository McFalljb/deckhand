//! Who a script is, and so what it may do.

use deckhand_kit::ActionSpec;
use deckhand_protocol::{
    command::{Command, CommandName},
    error::{ErrorCode, Refusal},
    number::Count,
    plugin::PluginCall,
    text::{Line, Sha256},
};
use serde_json::{Value, json};

/// The three kinds of script the window runs, each in QuickJS contexts of its own.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Trust {
    /// `window/defaults`, shipped with the app: one context for all its panels.
    Bundled,
    /// The user's own files, with the same authority: one context for all of them.
    User,
    /// A third party's, by its mod id: a context per mod, and only its own actions.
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
/// The later, the less it is trusted.
#[derive(Clone, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Origin {
    Bundled,
    UserOverride,
    Mod(String),
}

/// What a script asks. A mod's can only be [`Request::ModAction`] with its own id: [`gate`] is the one place that makes one.
#[derive(Clone, PartialEq, Debug)]
pub enum Request {
    /// A command of the core's, to send as the user's.
    Command { origin: Origin, command: Box<Command> },
    /// One of [`WINDOWS_OWN`], which no core hears of.
    OfTheWindow { origin: Origin, command: Value },
    /// The core runs it as that mod, never as the user. Which one and which package of it, the window says.
    ModAction(PluginCall),
}

impl Request {
    /// Whose script asks.
    pub fn origin(&self) -> Origin {
        match self {
            Self::Command { origin, .. } | Self::OfTheWindow { origin, .. } => origin.clone(),
            Self::ModAction(call) => Origin::Mod(call.plugin.to_string()),
        }
    }

    /// The command's `type`.
    pub fn name(&self) -> &str {
        match self {
            Self::Command { command, .. } => command.name().as_str(),
            Self::OfTheWindow { command, .. } => command["type"].as_str().unwrap_or_default(),
            Self::ModAction(_) => CommandName::PluginAction.as_str(),
        }
    }

    #[cfg(test)]
    pub fn json(&self) -> Value {
        match self {
            Self::Command { command, .. } => serde_json::to_value(command).unwrap(),
            Self::OfTheWindow { command, .. } => command.clone(),
            Self::ModAction(call) => serde_json::to_value(Command::from(call.clone())).unwrap(),
        }
    }
}

/// `command({type: "review_mod", id})`: the window asks the user whether a mod that is held may run again.
pub const REVIEW_MOD: &str = "review_mod";
/// `command({type: "review_remote_panel", machine, plugin, package})`: only the window may ask about
/// showing this version of a remote panel. The host returns Unsupported until it has the native prompt.
pub const REVIEW_REMOTE_PANEL: &str = "review_remote_panel";
/// `command({type: "set_editor", ...})`: some of the editor's settings, which the window keeps itself
/// (`editor.json`; what they are now is `ui.editor`).
pub const SET_EDITOR: &str = "set_editor";
/// `command({type: "save_and_rename", from, to})`: a `file.move` for which the window first saves what has
/// unsaved text there. The answer to one it refused for that.
pub const SAVE_AND_RENAME: &str = "save_and_rename";
/// What `command` takes besides the core's commands.
pub const WINDOWS_OWN: [&str; 5] = [REVIEW_MOD, REVIEW_REMOTE_PANEL, SET_EDITOR, SAVE_AND_RENAME, CHOOSE_UI];
/// A bundled button can only open the host picker, never name a selection.
pub const CHOOSE_UI: &str = "choose_ui";

/// `NeverFromAPanel` in `window/defaults/lib/store.d.ts`, which says why: what answers for the user, and what the window says for
/// itself. Neither a panel of Deckhand's nor one of the user's can send it, whatever its types say.
pub(crate) const NEVER: [CommandName; 18] = {
    use CommandName as C;
    [
        C::ConfirmAccept,
        C::ConfirmCancel,
        C::AskAnswer,
        C::PluginApprove,
        C::PluginPropose,
        C::PluginPromptReply,
        C::HolderReplace,
        C::PluginApproveRemotePanel,
        C::PluginReport,
        C::UiLookSet,
        C::BrowserTakeOver,
        C::RequestCancel,
        C::RequestOutcome,
        C::BrowserAnswerDialog,
        C::BrowserAnswerPermission,
        C::BrowserAnswerPopup,
        C::BrowserAnswerUpload,
        C::BrowserDownload,
    ]
};

/// Whether no script may ever have it sent, by whatever way: only the user's own hand on the window's own screens does.
pub fn is_never_a_scripts(name: CommandName) -> bool {
    NEVER.contains(&name)
}

/// Why a script's request goes nowhere.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum No {
    /// It is thrown: a mod has no `command` at all.
    Throws(String),
    /// Its promise ends with this: a panel's `command` never fails.
    Ends(End),
}
impl No {
    fn not_allowed() -> Self {
        Self::Ends(End::NotAllowed)
    }
}

/// How a command ended, for the script that sent it: `Ended` in `window/defaults/lib/store.d.ts`.
#[derive(Clone, PartialEq, Debug)]
pub enum End {
    /// Of the core.
    Of(deckhand_session::End),
    /// It did nothing: this script may not.
    NotAllowed,
    /// A command of the window's own is done.
    Ok(Value),
}
impl From<deckhand_session::End> for End {
    fn from(end: deckhand_session::End) -> Self {
        Self::Of(end)
    }
}
impl From<Refusal> for End {
    fn from(refusal: Refusal) -> Self {
        Self::Of(deckhand_session::End::Refused(refusal))
    }
}
impl End {
    /// `command`: the one that ended so, by its `type`. **What the user is asked, and the token of it, is for the window's own prompts
    /// alone** (as in `views::message`), and the reply to `state.get` has these rows, too.
    pub fn json(&self, command: &str) -> Value {
        use deckhand_session::{End as E, WhyNot};
        let not_run = |why: &str| json!({ "end": "not_run", "why": why });
        match self {
            Self::Ok(reply) => json!({ "end": "ok", "reply": reply }),
            Self::NotAllowed => not_run("not_allowed"),
            Self::Of(E::Done { reply, .. }) => {
                let mut end = json!({ "end": "ok", "reply": reply });
                if command == CommandName::StateGet.as_str() {
                    end["reply"]["asks"] = json!([]);
                }
                end
            }
            Self::Of(E::AlreadyDone) => json!({ "end": "done" }),
            Self::Of(E::Refused(refusal)) => json!({ "end": "refused", "refusal": refusal }),
            Self::Of(E::NotRun(WhyNot::Offline)) => not_run("offline"),
            Self::Of(E::NotRun(WhyNot::TooLarge)) => not_run("too_large"),
            Self::Of(E::NotRun(WhyNot::LinkLost)) => not_run("link_lost"),
            // (the window's own bound on what waits: a panel hears it as the core would say it)
            Self::Of(E::NotRun(WhyNot::TooMany)) => Self::from(Refusal::new(ErrorCode::QueueFull, "Too much waits for an answer already.")).json(command),
            Self::Of(E::Unknown(Some(refusal))) => json!({ "end": "unknown", "refusal": refusal }),
            Self::Of(E::Unknown(None)) => json!({ "end": "unknown" }),
        }
    }
}

/// What a script called.
pub(crate) enum Call<'a> {
    Command(&'a Value),
    /// `package`: the one of this mod that runs.
    Action {
        mod_id: Option<&'a str>,
        package: Option<(Sha256, Count)>,
        action_id: &'a str,
    },
}

/// The authority check: what `trust` may ask for, or why not. `by_hand`: the user's own press runs now.
pub(crate) fn gate(trust: &Trust, call: Call, by_hand: bool) -> Result<Request, No> {
    match (trust, call) {
        (Trust::Bundled | Trust::User, Call::Command(command)) => {
            let origin = trust.origin();
            let name = command["type"].as_str().unwrap_or_default();
            // Reviews put a prompt over everything; the others write files or say what is written to them.
            if WINDOWS_OWN.contains(&name) {
                return if by_hand && (name != CHOOSE_UI || *trust == Trust::Bundled) { Ok(Request::OfTheWindow { origin, command: command.clone() }) } else { Err(No::not_allowed()) };
            }
            let refused = |code, why: String| No::Ends(Refusal::new(code, why).into());
            let known = CommandName::from_name(name).ok_or_else(|| refused(ErrorCode::UnknownCommand, format!("There is no command `{name}`.")))?;
            // (what installs an agent runs a program: only Setup has it done, and only as the user presses there)
            if NEVER.contains(&known) || known == CommandName::AgentInstall && !(by_hand && *trust == Trust::Bundled) {
                return Err(No::not_allowed());
            }
            let command = serde_json::from_value(command.clone()).map_err(|why| refused(ErrorCode::BadArguments, why.to_string()))?;
            Ok(Request::Command { origin, command: Box::new(command) })
        }
        (Trust::Mod(id), Call::Command(command)) => {
            let what = command["type"].as_str().unwrap_or("command");
            Err(No::Throws(format!("the mod {id} may not send `{what}`: a mod's interface can only run its own actions, with action(id)")))
        }
        (Trust::Mod(id), Call::Action { mod_id, package, action_id }) => {
            if mod_id.is_some_and(|other| other != id) {
                return Err(No::Throws(format!("the mod {id} may not run an action of the mod {}", mod_id.unwrap_or_default())));
            }
            let action = Line::new(action_id).ok().filter(|_| !action_id.is_empty()).ok_or_else(|| No::Throws("action(id) needs an id".into()))?;
            let (Ok(plugin), Some((package, generation))) = (id.parse(), package) else { return Err(No::Throws(format!("the mod {id} doesn't run"))) };
            Ok(Request::ModAction(PluginCall { plugin, package, generation: Some(generation), action, args: None, session: None }))
        }
        (_, Call::Action { .. }) => Err(No::Throws("action(id) is a mod's; a panel sends command({type: \"plugin.action\", ...})".into())),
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

    const DTS: &str = include_str!("../../../defaults/lib/store.d.ts");

    fn sends(trust: &Trust, command: &Value, by_hand: bool) -> Result<Request, No> {
        gate(trust, Call::Command(command), by_hand)
    }

    #[test]
    fn a_mod_can_only_ever_make_its_own_action() {
        let own = Trust::Mod("tidy".into());
        let package = Some((Sha256([7; 32]), 2.into()));
        let commands = [json!({"type": "session.close"}), json!({"type": "plugin.action", "plugin": "tidy", "action": "x"}), json!({"type": "review_mod"}), json!({}), json!("quit"), Value::Null];
        for command in &commands {
            assert!(matches!(sends(&own, command, true), Err(No::Throws(why)) if why.contains("tidy")), "{command}");
        }
        for (mod_id, ok) in [(None, true), (Some("tidy"), true), (Some("other"), false), (Some(""), false), (Some("Tidy"), false)] {
            let made = gate(&own, Call::Action { mod_id, package, action_id: "refresh" }, true);
            assert_eq!(made.is_ok(), ok, "{mod_id:?}");
            if let Ok(made) = made {
                assert_eq!(made.json(), json!({"type": "plugin.action", "plugin": "tidy", "package": "07".repeat(32), "generation": 2, "action": "refresh"}));
                assert_eq!(made.origin(), Origin::Mod("tidy".into()));
            }
        }
        assert!(gate(&own, Call::Action { mod_id: None, package, action_id: "" }, true).is_err());
        assert!(gate(&own, Call::Action { mod_id: None, package: None, action_id: "x" }, true).is_err(), "none of it runs");
        assert!(gate_run(&own, "palette").is_err());
    }

    #[test]
    fn a_panel_sends_as_the_user_and_keeps_its_origin() {
        let command = json!({"type": "session.close", "session": "ses_3"});
        for trust in [Trust::Bundled, Trust::User] {
            let made = sends(&trust, &command, false).unwrap();
            assert_eq!((made.origin(), made.name(), made.json()), (trust.origin(), "session.close", command.clone()));
            for (wrong, code) in [
                (json!({"session": "ses_3"}), "unknown_command"),
                (json!({"type": "close_session"}), "unknown_command"),
                (json!({"type": "session.close"}), "bad_arguments"),
                (json!({"type": "session.close", "session": 3}), "bad_arguments"),
            ] {
                let Err(No::Ends(end)) = sends(&trust, &wrong, true) else { panic!("{wrong}") };
                assert_eq!((&end.json("")["end"], &end.json("")["refusal"]["code"]), (&json!("refused"), &json!(code)), "{wrong}");
            }
            assert!(gate(&trust, Call::Action { mod_id: Some("tidy"), package: None, action_id: "x" }, true).is_err());
            assert_eq!(gate_run(&trust, "palette").unwrap().id, "palette");
            assert!(gate_run(&trust, "no_such").is_err());
        }
    }

    /// The types and the window name the same ones, and what is refused is so before its arguments are read.
    #[test]
    fn no_panel_answers_for_the_user() {
        let listed = DTS.split_once("export type NeverFromAPanel =").unwrap().1.split_once(';').unwrap().0;
        let listed: std::collections::BTreeSet<&str> = listed.split('"').skip(1).step_by(2).collect();
        assert_eq!(listed, NEVER.iter().map(|name| name.as_str()).collect());
        for name in listed {
            for (trust, by_hand) in [(Trust::Bundled, true), (Trust::Bundled, false), (Trust::User, true), (Trust::User, false)] {
                let end = sends(&trust, &json!({ "type": name, "ask": "ask_1", "token": "x" }), by_hand);
                assert_eq!(end, Err(No::Ends(End::NotAllowed)), "{name}");
            }
        }
        assert_eq!(End::NotAllowed.json(""), json!({ "end": "not_run", "why": "not_allowed" }));
        // (it is Setup's alone, as the user presses there)
        let install = json!({ "type": "agent.install", "harness": "claude" });
        for (trust, by_hand, may) in [(Trust::Bundled, true, true), (Trust::Bundled, false, false), (Trust::User, true, false)] {
            assert_eq!(sends(&trust, &install, by_hand) != Err(No::Ends(End::NotAllowed)), may, "{trust:?} {by_hand}");
            assert_eq!(sends(&trust, &json!({"type":"choose_ui"}), by_hand).is_ok(), may);
        }
    }

    #[test]
    fn each_end_is_one_that_the_panels_types_have() {
        use deckhand_session::{End as E, WhyNot};
        let refusal = || Refusal::new(ErrorCode::Busy, "It is.");
        let ends = [
            (E::Done { reply: serde_json::from_value(json!({ "a": 1 })).unwrap(), texts: vec![] }, json!({ "end": "ok", "reply": { "a": 1 } })),
            (E::AlreadyDone, json!({ "end": "done" })),
            (E::Refused(refusal()), json!({ "end": "refused", "refusal": { "code": "busy", "message": "It is." } })),
            (E::NotRun(WhyNot::Offline), json!({ "end": "not_run", "why": "offline" })),
            (E::NotRun(WhyNot::TooLarge), json!({ "end": "not_run", "why": "too_large" })),
            (E::NotRun(WhyNot::LinkLost), json!({ "end": "not_run", "why": "link_lost" })),
            (E::NotRun(WhyNot::TooMany), json!({ "end": "refused", "refusal": { "code": "queue_full", "message": "Too much waits for an answer already." } })),
            (E::Unknown(None), json!({ "end": "unknown" })),
            (E::Unknown(Some(refusal())), json!({ "end": "unknown", "refusal": { "code": "busy", "message": "It is." } })),
        ];
        for (end, said) in ends {
            assert_eq!(End::from(end).json("session.close"), said);
        }
    }
}
