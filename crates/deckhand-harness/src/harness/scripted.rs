//! Two harnesses that no user has, for tests of what all have in common, here and in the domains above. Their adapters say what a test
//! needs, and their programs never run: the made-up session holder has them. A core that is given them has `Script` among its parts.

use std::time::Duration;

use super::*;
use crate::{
    engine::{
        On,
        io::{
            Outside,
            files::{Last, Over},
        },
        on,
    },
    model::{Domain, Model, place::Place, rows::state},
};
use deckhand_protocol::{activity::Reporter, agent::Confinement, error::Refusal, id::ConversationId, text::Wall, version::Release};
use serde::{
    Deserialize,
    de::{IntoDeserializer, value::Error},
};

state! {
    /// What a test has these two say, and what they were told.
    pub struct Script {
        told: Kept<(), String> = "probe_told",
        needs: Kept<(AgentId, OfferKind), bool> = "probe_needs",
    }
}
pub enum News {}
impl Domain for Script {}
/// The last thing that an agent of theirs was told, like `agt_1 reloads`.
pub fn told(model: &Model) -> Option<&str> {
    model[Script].told.get(&()).map(|it| &**it)
}
pub fn set_told(cx: &mut Cx<'_>, it: &str) {
    cx.model[Script].told.insert((), it.into());
}
/// It needs this from now on. `restart`: only a new start helps.
pub fn set_needs(cx: &mut Cx<'_>, agent: AgentId, offer: OfferKind, restart: bool) {
    cx.model[Script].needs.insert((agent, offer), restart);
}

pub struct Scripted {
    facts: &'static Facts,
    /// Whether it can be told what a new conversation is called.
    names: bool,
}
/// A link-reporting tab for exercising the actual Pi integration handshake without starting Pi.
pub static PI: Scripted = Scripted {
    facts: &Facts {
        harness: "pi",
        name: "Pi",
        program: "pi",
        installs: &INSTALLS,
        home: ".pi",
        ways: &[Way { reporter: Reporter::Link, ..TERMINAL }],
        flags: FLAGS,
        accounts: None,
        types: Some(&TYPES),
    },
    names: true,
};
pub static NAMES: Scripted = Scripted {
    facts: &Facts { harness: "scripted", name: "Scripted", program: "scripted", installs: &INSTALLS, home: ".scripted", ways: WAYS, flags: FLAGS, accounts: Some(&ACCOUNTS), types: Some(&TYPES) },
    names: true,
};
/// A stand-in for Pi's live link. Only desks testing Pi's conversation commands install it.
pub static PI: Scripted = Scripted {
    facts: &Facts {
        harness: "pi",
        name: "Pi",
        program: "scripted",
        installs: &INSTALLS,
        home: ".pi",
        ways: &[Way { reporter: Reporter::Link, ..TERMINAL }],
        flags: FLAGS,
        accounts: None,
        types: None,
    },
    names: true,
};
/// This one chooses that itself, and runs only in a terminal.
pub static SILENT: Scripted = Scripted {
    facts: &Facts {
        harness: "silent",
        name: "Silent",
        program: "silent",
        installs: &Installs { folders: &[], npm: None, called: &[], versions: None },
        home: ".silent",
        ways: &[TERMINAL],
        flags: FLAGS,
        accounts: None,
        types: Some(&Types { begins_silent: true, ..TYPES }),
    },
    names: false,
};

/// This one has the accounts and the flags of Antigravity, whose list is a file that others change, too. It says how much it thinks.
pub static SHARES: Scripted = Scripted {
    facts: &Facts {
        harness: "shares",
        name: "Shares",
        program: "shares",
        installs: &Installs { folders: &[], npm: None, called: &[], versions: None },
        home: ".gemini",
        ways: &[Way { can: Cans { thinking: Can::Yes, ..ALL }, ..TERMINAL }],
        flags: &flags::ANTIGRAVITY,
        accounts: Some(&accounts::ANTIGRAVITY),
        types: Some(&TYPES),
    },
    names: true,
};

/// Each way that there is.
const INSTALLS: Installs = Installs {
    folders: &[Folder { var: Some("SCRIPTED_DIR"), at: &[], inside: "bin", keeps: Keeps::Programs }, Folder { var: None, at: &[".scripted/bin", ".local/bin"], inside: "", keeps: Keeps::Programs }],
    npm: Some("@scripts/scripted"),
    called: &["scripted", "scripted@latest"],
    versions: Some("/scripted/versions/"),
};
const fn release(major: u32) -> Release {
    Release { major, minor: 0, patch: 0 }
}
const ALL: Cans = {
    use Can::Yes;
    Cans { goes_on: Yes, copies: Yes, first_prompt: Yes, model: Yes, thinking: Can::No("Scripted always thinks the same."), prompt: Yes, interrupt: Yes, reload: Yes, rename: Yes, switch: Yes }
};
const TERMINAL: Way = Way { terminal: true, from: release(2), reporter: Reporter::Hooks, can: ALL };
const WAYS: &[Way] = &[
    TERMINAL,
    Way {
        terminal: true,
        from: release(1),
        reporter: Reporter::Hooks,
        can: Cans { first_prompt: Can::No("Scripted takes a prompt from release 2 on."), prompt: Can::No("Scripted takes a prompt from release 2 on."), ..ALL },
    },
    Way { terminal: false, from: release(2), reporter: Reporter::Link, can: Cans { first_prompt: Can::NotYet("It takes one once it has connected."), ..ALL } },
];
/// As Claude Code, whose signs v1 knew.
const TYPES: Types =
    Types { commands: &['!', '/', '#', '&'], words: &[("@", Some(&['/', '~', '.']))], paste: ["\x1b[200~", "\x1b[201~"], enter: "\r", rests: Duration::from_millis(80), begins_silent: false };
const FLAGS: &Flags = {
    const fn flag(name: &'static str, value: Value, means: Means) -> Flag {
        Flag { name, short: None, value, means }
    }
    const ALL: &[Flag] = &[
        flag("--go-on", Value::One, Means::Ours),
        Flag { short: Some('m'), ..flag("--model", Value::One, Means::Model) },
        flag("--thinking", Value::One, Means::Thinking),
        flag("--fast", Value::None, Means::Safe),
        flag("--confined", Value::One, Means::Safe),
        flag("--theme", Value::One, Means::Plain),
        flag("--ask-nothing", Value::None, Means::Asks(&[])),
        flag("--home", Value::One, Means::Account),
    ];
    &Flags { these: ALL, others: true, joins: true, thinks: &[], never_asks: Some("--ask-nothing") }
};
/// As Claude Code has them.
const ACCOUNTS: Accounts = Accounts { var: Some("SCRIPTED_HOME"), marks: &["signed-in"], sign_ins: &["signed-in"], beside: &[(None, "", ".scripted")], nested: true, shared: None };
/// With `--confined=…` it is confined like that, whatever it was to be.
fn said(flags: &[String]) -> Option<Confinement> {
    let word = flags.iter().find_map(|flag| flag.strip_prefix("--confined="))?;
    Confinement::deserialize(IntoDeserializer::<Error>::into_deserializer(word)).ok()
}

impl Harness for Scripted {
    fn facts(&self) -> &'static Facts {
        self.facts
    }
    fn plan(&self, ready: &Ready<'_>) -> Result<Own, Refusal> {
        let (chosen, applied) = (&ready.wish.chosen, ready.applied);
        assert_eq!([&applied.model, &applied.thinking].map(|it| it.as_ref().map(|(it, _)| it)), [chosen.model.as_ref(), chosen.thinking.as_ref()]);
        let named = |id: &ConversationId| id.local.as_str().to_string();
        let fresh = self.names.then(|| ConversationId::named(ready.fresh).expect("a UUID is one"));
        let mut args = if let Some(atlas) = &ready.wish.atlas {
            let mut args = vec!["--session-dir".into(), atlas.session_dir.told().into_string()];
            if let Some(source) = &atlas.source {
                let flag = if matches!(ready.wish.talk, Talk::CopyOf(_)) { "--fork" } else { "--session" };
                args.extend([flag.into(), source.told().into_string()]);
            }
            if !matches!(ready.wish.talk, Talk::GoesOn { .. }) {
                args.extend(["--session-id".into(), ready.fresh.into()]);
            }
            args.extend(atlas.extra_args.clone());
            args
        } else {
            let mut args = match &ready.wish.talk {
                Talk::New => vec![],
                Talk::GoesOn { conversation, .. } => vec!["--go-on".into(), named(conversation)],
                Talk::CopyOf(conversation) => vec!["--copy".into(), named(conversation)],
            };
            if let (Some(fresh), false) = (&fresh, matches!(ready.wish.talk, Talk::GoesOn { .. })) {
                args.extend(["--new".into(), named(fresh)]);
            }
            args
        };
        // Shares lets its program remember changes made during the conversation unless the caller chooses anew.
        let remembers = self.facts.harness == "shares" && matches!(ready.wish.talk, Talk::GoesOn { .. });
        for (flag, setting) in [("--model", &applied.model), ("--effort", &applied.thinking)] {
            if let Some((value, _)) = setting.as_ref().filter(|(_, from)| !remembers || *from != From::Before) {
                args.extend([flag.into(), value.as_str().into()]);
            }
        }
        args.extend(ready.wish.chosen.flags.clone());
        let said = said(&ready.wish.chosen.flags);
        let is_kept = self.names && ready.confine == Confinement::ReadOnly && said.is_none();
        args.extend(is_kept.then(|| "--read-only".into()));
        args.extend(ready.prompt.map(|prompt| prompt.as_str().into()));
        let confinement = said.unwrap_or(if is_kept { Confinement::ReadOnly } else { Confinement::None });
        Ok(Own { args, sets: [].into(), conversation: fresh, confinement, shell: ready.shell || !self.names })
    }
    /// Each is a file in `talks`, and says when it began.
    fn find(&self, outside: &mut dyn Outside, home: &Place, which: Which<'_>) -> Found {
        let Which::One(conversation) = which else { panic!("no test looks for all") };
        let at = home.inside(&format!("talks/{}", conversation.local.as_str())).expect("a name");
        let files = outside.files();
        match files.at(&at, Last::Followed) {
            Err(why) => Found { them: vec![], whole: Err(why) },
            Ok(found) if found.is.is_none() => Found { them: vec![], whole: Ok(()) },
            Ok(_) => {
                let text = files.read(&at, 100, Over::Refuse).expect("it was just there").bytes;
                let began = str::from_utf8(&text).unwrap().parse().ok().map(Wall::at);
                Found { them: vec![Conversation { conversation: conversation.clone(), folder: None, began }], whole: Ok(()) }
            }
        }
    }
    fn act(&self, cx: &mut Cx<'_>, agent: AgentId, what: Do) -> Result<On<()>, Refusal> {
        let typed = if let Do::Prompt(text) = &what { composer::types_for(cx.model, agent).map(|_| What::Prompt(text.clone())) } else { None };
        let what = match what {
            Do::Prompt(text) => format!("{agent} is given {}", text.as_str()),
            Do::Interrupt => format!("{agent} is interrupted"),
            Do::Reload => format!("{agent} reloads"),
            Do::Rename(name) => format!("{agent} is called {name}"),
            Do::Model(model) => format!("{agent} has {model}"),
        };
        set_told(cx, &what);
        if let Some(what) = typed {
            return Ok(until_taken(give(cx, agent, Give { what, within: None })?, Duration::from_secs(3600)));
        }
        // (a test says how it went with `Cx::end_of`, or lets the time go by)
        Ok(on::end_of(&agent, Duration::from_secs(1)))
    }
    fn needs(&self, model: &Model, agent: AgentId, offer: OfferKind) -> Option<bool> {
        model[Script].needs.get(&(agent, offer)).copied()
    }
}
