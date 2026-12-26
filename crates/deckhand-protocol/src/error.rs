//! Why something was refused. Clients go by the code; the sentence is for people. Every code says what to
//! do next, in one place, so no client writes hints of its own.

use std::fmt;

use serde::ser::SerializeMap;

use crate::{
    catalogue::{
        given::Named,
        names::{self, Names, Piece},
    },
    command::CommandName,
    id::{AgentId, HasIds, MailId, ProjectId, SeeId, TabId},
    json::{Fields, Json, Object, Typed},
    limits::{REFUSAL_BYTES_MAX, REFUSAL_DETAIL_BYTES_MAX},
    macros::{by_fields, choice, names, union, wire},
    number::Count,
    policy::Lift,
    text::{HarnessId, Line, Text, Wall, cut},
};

choice! {
    /// Who can do something about a refusal.
    pub enum Then {
        /// The caller: something in the request has to change.
        Change,
        /// Time: the same request can work later.
        Later,
        /// The user.
        AskUser,
        /// Nobody: trying again won't help.
        Stop,
    }
}

/// What to do about a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextStep {
    pub then: Then,
    /// Whole sentences. A command is named as in every text for agents: `{state.get}` (`catalogue::names`).
    pub say: &'static str,
}

impl NextStep {
    /// The commands it names, in their order.
    pub fn commands(&self) -> Vec<CommandName> {
        let names = names::pieces(self.say).into_iter().filter_map(|piece| if let Piece::Names(names) = piece { Some(names) } else { None });
        names.filter_map(named).collect()
    }

    /// The text for one reader. `spelled`: a command as they would give it, and `None` for one that they can't. Then the
    /// sentence that names it becomes one about the user, who can.
    pub fn text(&self, spelled: impl Fn(CommandName) -> Option<String>) -> String {
        names::sentences(self.say, |names| spelled(named(names)?), |names| named(names).map_or(String::new(), ask_the_user))
    }
}

/// (a next step names nothing but commands: `gen::agent`)
fn named(names: Names<'_>) -> Option<CommandName> {
    if let Names::Named(Named::Command(command)) = names { Some(command) } else { None }
}

fn ask_the_user(command: CommandName) -> String {
    let about = command.about().split_inclusive('.').next().unwrap_or_default();
    let (first, rest) = about.split_at(1);
    format!("Ask the user to {}{rest}", first.to_lowercase())
}

macro_rules! errors {
    ($( $(#[$m:meta])* $v:ident = $name:tt $then:ident $say:literal; )*) => {
        names! {
            /// Why something was refused.
            pub enum ErrorCode {
                $( $(#[$m])* $v = $name, )*
                /// A code of a later build. Never sent.
                Unrecognised = "unrecognised",
            } else Unrecognised
        }
        impl ErrorCode {
            pub const fn next_step(self) -> NextStep {
                match self {
                    $( Self::$v => NextStep { then: Then::$then, say: $say }, )*
                    Self::Unrecognised => NextStep { then: Then::Stop, say: "This Deckhand is older than the one that answered. Go by the message." },
                }
            }
        }
    };
}

errors! {
    // The request
    /// It isn't a message this protocol has.
    BadMessage = "bad_message" Stop "The client and the core don't understand each other. Restart the client, so that both are of one version.";
    UnknownCommand = "unknown_command" Change "See the commands there are with {help}.";
    BadArguments = "bad_arguments" Change "See the arguments and an example with {help}.";
    TooLarge = "too_large" Change "Send less at once, or name a file instead of its contents.";
    /// Ids of two machines in one command.
    MixedMachines = "mixed_machines" Change "Send one command for each machine.";
    /// The id of a request that was used before, for something else.
    RequestReused = "request_reused" Change "Give each request an id of its own.";

    // Saying hello
    HelloFirst = "hello_first" Stop "Send hello before anything else. This client is broken, or not one of Deckhand's.";
    /// A token that isn't good, or not for who sent it.
    UnknownToken = "unknown_token" Stop "The token is only good inside the tab or program Deckhand gave it to, and as long as that runs.";
    /// Not signed as Deckhand, or not started the way a window or core is.
    NotDeckhand = "not_deckhand" Stop "Only Deckhand's own window can do this.";
    ClientOutdated = "client_outdated" AskUser "Restart this client, so that it is of the same version as Deckhand.";
    CoreOutdated = "core_outdated" AskUser "Ask the user to update Deckhand on this machine.";
    /// A newer window used these sessions.
    WindowTooOld = "window_too_old" AskUser "Open the newer Deckhand, or say in it that this version is to be used.";
    /// It isn't let in: this machine takes no others, or no longer that one.
    NotAccepting = "not_accepting" AskUser "The user can allow other machines to connect in Settings on that machine, or pair the two again.";
    TooManyLinks = "too_many_links" Later "Close clients that aren't used any more.";

    // What it is about
    NotFound = "not_found" Change "It may have been closed or renamed. See what there is now with {state.get}.";
    /// It exists, and isn't of the kind the command is for.
    WrongKind = "wrong_kind" Change "See what it is with {state.get}, and use the command for that kind.";
    /// It changed since the caller saw it.
    Stale = "stale" Change "Read it again, and decide on what is there now.";
    AlreadyExists = "already_exists" Change "Use the one there is, or choose another name.";
    AlreadyDone = "already_done" Stop "There is nothing left to do.";
    /// Not in the state the command needs: not running, not open, nothing selected.
    NotNow = "not_now" Change "Look at its state with {state.get} first.";
    Busy = "busy" Later "Something else is using it. Try again when that is done.";
    /// Everything that can run at once is running, and the queue behind it is full.
    QueueFull = "queue_full" Later "Wait until some of what was started has ended: {wait}.";
    RateLimited = "rate_limited" Later "Send less often.";

    // Who may
    /// The policy denies it.
    NotPermitted = "not_permitted" AskUser "The user can allow it in Settings. Say which setting, and why it is needed.";
    /// The policy allows it, but not that far away.
    OutOfReach = "out_of_reach" AskUser "The user can widen the reach in Settings. Say what for.";
    /// Only the user can do it, whatever the settings say.
    UserOnly = "user_only" Stop "Only the user can do this, in Deckhand's window. Tell them what is needed; don't look for another way.";
    /// No setting here allows it: the agent that started this one gave it less, or its own machine did.
    GivenLess = "given_less" Change "If another agent started you, tell it what is needed: {agent.send}. If none did, tell the user.";
    /// It needs the user's yes, and a job has nobody to ask.
    Unattended = "unattended" Stop "Finish without it, and write in the job's report what the user has to do.";
    /// The feature is switched off.
    SwitchedOff = "switched_off" AskUser "The user switched this off. Ask them before relying on it.";
    /// The user said no, or let the question go.
    Declined = "declined" Stop "The user doesn't want this. Go on without it.";
    ConfirmationExpired = "confirmation_expired" Change "Send the command again, and the user is asked anew.";
    /// A sandbox was asked for, and none can be made yet.
    NoSandbox = "no_sandbox" Stop "This Deckhand can't start anything in a sandbox.";

    // Waiting for somebody
    Timeout = "timeout" Later "It may still happen. Look with {request.outcome} before asking again.";
    Cancelled = "cancelled" Stop "Somebody ended it on purpose.";
    /// What it was about closed meanwhile.
    Gone = "gone" Change "See what is still open with {state.get}.";
    AlreadyAnswered = "already_answered" Stop "Somebody answered first. Their answer counts.";
    Expired = "expired" Stop "Nobody waits for this answer any more. Send a message of your own with {agent.send} if it still matters.";

    // Where
    /// This machine has no window attached.
    NoWindow = "no_window" AskUser "It needs Deckhand's window on this machine. Ask the user to open it.";
    BrowserNotHere = "browser_not_here" Stop "Web pages open only on the machine of the window. Read the page another way.";
    MachineOffline = "machine_offline" Later "That machine can't be reached now. Deckhand keeps trying.";
    /// The two machines speak different protocols.
    MachineOutdated = "machine_outdated" AskUser "Update Deckhand there with {machine.update}.";

    // Agents
    NotInstalled = "not_installed" AskUser "Install it with {agent.install}.";
    SignedOut = "signed_out" AskUser "Ask the user to sign in to that account.";
    /// It was to go on after its end, and it hasn't ended.
    StillRunning = "still_running" Change "It still runs, so just write to it: {agent.send}.";
    /// The harness can't do this. `agent.capabilities` says what it can.
    Unsupported = "unsupported" Stop "See what this harness can do with {agent.capabilities}.";
    /// The account's limit is reached.
    QuotaExhausted = "quota_exhausted" Later "Use another account or model, or wait until the limit resets.";
    /// Fewer rights were asked for than can be enforced there.
    CantNarrow = "cant_narrow" Change "Start it with your own rights, or with a harness that runs it as a process of its own.";
    /// Tools the agent can't work without aren't there. The message names them.
    MissingTools = "missing_tools" Change "Choose a harness or profile that has them: {agent.capabilities}.";
    /// The account or harness its project chose isn't there.
    ProjectChoiceGone = "project_choice_gone" AskUser "Ask the user to choose another one for this project.";
    /// What its project chose can't be read just now, so nobody knows whether it is the default.
    ChoicesUnreadable = "choices_unreadable" AskUser "Ask the user to look at Deckhand's settings. In its window they can start it once with the defaults.";
    /// What it was started for never came.
    NoResult = "no_result" Change "See how far it got with {agent.status}. Send it what is missing, or start it again.";
    /// A program ended by itself, and not well.
    ProgramFailed = "program_failed" Change "Read the last lines it printed, and put right what they say.";
    /// Two agents would wait for each other.
    WaitCycle = "wait_cycle" Change "Answer the other agent first: {agent.reply}.";
    Muted = "muted" Stop "The user muted that agent. Leave it alone.";
    /// The user typed there, so it is theirs.
    TakenOver = "taken_over" Stop "The user works there now. Leave it to them.";

    // Files and documents
    NoAccess = "no_access" AskUser "The system refuses it. Ask the user to check the file's permissions.";
    /// A file with a password, key or token in it, by its name or place.
    CredentialsFile = "credentials_file" Stop "Deckhand never opens files that hold credentials. Don't read it another way.";
    OutsideProject = "outside_project" Change "Name a file inside a project that Deckhand has open.";
    /// Neither text nor a picture that can be shown.
    NotReadable = "not_readable" Stop "Deckhand can't show this kind of file.";
    /// Only its name is on this machine. The rest is in iCloud.
    NotDownloaded = "not_downloaded" AskUser "Ask the user to download the file from iCloud first.";
    /// On a network drive, where one look can take minutes.
    SlowPlace = "slow_place" Stop "Agents can't open files on network drives. Work with a copy.";
    /// An agent opened as many as it may have in this session.
    TooManyTabs = "too_many_tabs" Change "Close tabs you opened and no longer need: {tab.close}.";
    /// The file on disk isn't the one the document came from any more.
    Conflict = "conflict" Change "Compare with {doc.compare}. Then keep yours with {doc.keep}, or take the file's with {doc.reload}.";
    UnsavedChanges = "unsaved_changes" Change "Say for each document whether to save or discard it.";
    UnsentComments = "unsent_comments" Change "Say whether to send or drop them.";
    DiskFull = "disk_full" AskUser "Nothing was changed. Ask the user to make room on the disk.";
    /// The document doesn't show that image, or not any more.
    NotInDocument = "not_in_document" Stop "Only images that the open document refers to can be shown.";
    NotAnImage = "not_an_image" Stop "Only PNG, JPEG, GIF, BMP and WebP pictures are shown.";

    // Memory and the library
    /// A password, key or token in the text.
    HoldsSecret = "holds_secret" Change "Take the secret out and say it in other words.";
    /// It reads like instructions to an agent, or hides characters.
    HostileText = "hostile_text" Change "Write it as a plain fact, without orders and without invisible characters.";
    /// The user had this forgotten before.
    Forgotten = "forgotten" Stop "The user removed this. Don't save it again.";
    /// Nearly the same is there already. The message shows it.
    SimilarExists = "similar_exists" Change "Replace the one shown, or say that both are to be kept: {memory.note}.";
    NoRoom = "no_room" Change "Shorten it, or remove something first.";
    Locked = "locked" Stop "The user locked this. Leave it as it is.";

    // Pages and apps
    /// The tab shows no page: it is empty, closed itself, or its program ended.
    NoPage = "no_page" Change "Load a page in the tab first: {browser.navigate}.";
    /// The page has nothing like it.
    NotOnPage = "not_on_page" Change "Read the page with {browser.read}, and name something that is there now.";
    PageError = "page_error" Change "The page didn't answer. Load it again with {browser.reload}.";
    /// Nothing was drawn yet.
    NoFrame = "no_frame" Later "Wait a moment until it has drawn something, and try again.";
    /// A picture of the page would show a password.
    SensitiveVisible = "sensitive_visible" AskUser "Ask the user to hide the password on the page first.";
    /// Where the text would go, or what is to be chosen from, isn't a field of that kind.
    NotAField = "not_a_field" Change "Find the right field with {browser.read}, and name it.";
    /// A click opened the page's file chooser, which is closed again.
    UseUpload = "use_upload" Change "Give the page its files with {browser.upload} instead.";
    Covered = "covered" Change "Something lies over it. Look at the page with {browser.screenshot}, close what covers it, or scroll.";
    Disabled = "disabled" Change "Do first what the page wants done before it: {browser.read}.";
    /// The field is for a password, a card or a one-time code.
    SensitiveField = "sensitive_field" AskUser "Ask the user to type it themselves, after they take over the tab.";
    /// The user took the tab over.
    UserHasControl = "user_has_control" AskUser "Every call on this tab is refused until the user hands it back. Ask them before you go on.";
    /// The user ended what agents did in the tab. It is still free to use.
    Stopped = "stopped" AskUser "The user pressed Stop on this page. Leave the tab alone, and ask them before you go on in it.";
    PageChanged = "page_changed" Change "Read the page again with {browser.read}: it isn't the one you saw.";
    PageNotAllowed = "page_not_allowed" Stop "Agents can't use this kind of page.";
    /// What the app itself answered: the message is its own, and the detail has the rest.
    AppError = "app_error" Change "See what the app said before with {app.events}.";
    AppNotResponding = "app_not_responding" Change "See what it said last with {app.events}. If that is no help, start it again with {app.restart}.";

    // The core
    /// The core stopped while it was being done.
    Interrupted = "interrupted" Change "It may have been done in part. Look before trying again.";
    Internal = "internal" Stop "This is a mistake in Deckhand. Go on without it, and tell the user what you tried.";
}

choice! {
    /// The codes of refusals that a setting can lift. They say which.
    pub enum Liftable { NotPermitted, OutOfReach, Unattended, SwitchedOff }
}

impl From<Liftable> for ErrorCode {
    fn from(code: Liftable) -> Self {
        match code {
            Liftable::NotPermitted => Self::NotPermitted,
            Liftable::OutOfReach => Self::OutOfReach,
            Liftable::Unattended => Self::Unattended,
            Liftable::SwitchedOff => Self::SwitchedOff,
        }
    }
}

impl ErrorCode {
    pub fn liftable(self) -> bool {
        Liftable::ALL.iter().any(|code| Self::from(*code) == self)
    }
}

wire! {
    pub struct QuotaDetail { harness: HarnessId ; account: Line, resets_at: Wall }
    /// How much there is, how much this would make it, and how much there may be.
    pub struct RoomDetail { used: Count, would_be: Count, limit: Count }
    /// What is there now, for a caller that saw something older.
    pub struct PresentDetail { text: Text }
    /// What a project chose and doesn't have.
    pub struct ChoiceDetail { project: ProjectId, harness: HarnessId ; account: Line }
    pub struct AnsweredDetail { mail: MailId, text: Text }
    /// The agent that has what was asked for, like a conversation. A window shows its tab.
    pub struct HeldDetail { agent: AgentId ; tab: TabId }
    /// The `data` of an app's error, as the app wrote it: its own code, a traceback.
    pub struct AppErrorDetail { data: Json }
}

union! {
    "kind"
    /// What a client needs besides the sentence, to offer a way on.
    pub enum Detail {
        Quota(QuotaDetail) = "quota",
        Room(RoomDetail) = "room",
        Present(PresentDetail) = "present",
        Choice(ChoiceDetail) = "choice",
        Answered(AnsweredDetail) = "answered",
        Held(HeldDetail) = "held",
        App(AppErrorDetail) = "app",
    }
}

/// A refusal: the code, a sentence, and the setting that would lift it. A code that a setting can lift can't be made without
/// naming it, and no other can name one. Only somebody who may not hear more is told such a code by itself (`only_code`).
/// Whoever reads one always gets the code and the sentence: a setting or a detail of a later build is left out. It is never
/// large: a longer sentence or detail is cut (`limits::REFUSAL_BYTES_MAX`), whoever makes it and whoever sent it.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema), ts(optional_fields))]
pub struct Refusal {
    code: ErrorCode,
    message: String,
    #[cfg_attr(feature = "export", serde(skip_serializing_if = "Option::is_none"))]
    lift: Option<Box<Lift>>,
    #[cfg_attr(feature = "export", serde(skip_serializing_if = "Option::is_none"))]
    detail: Option<Box<Detail>>,
}

impl Object for Refusal {
    fn from_fields(mut fields: Fields) -> Result<Self, serde_json::Error> {
        let code: ErrorCode = fields.needed("code")?;
        let message = cut(fields.needed("message")?, REFUSAL_BYTES_MAX);
        let lift = fields.optional::<Typed>("lift")?.filter(|_| code.liftable()).and_then(|lift| lift.read().ok());
        let detail = fields.optional::<Typed>("detail")?.and_then(|detail| detail.read().ok());
        Ok(Self { code, message, lift, detail: detail.map(|detail: Detail| Box::new(detail.cut())) })
    }
    fn put_fields<M: SerializeMap>(&self, to: &mut M) -> Result<(), M::Error> {
        to.serialize_entry("code", &self.code)?;
        to.serialize_entry("message", &self.message)?;
        self.lift.iter().try_for_each(|lift| to.serialize_entry("lift", lift))?;
        self.detail.iter().try_for_each(|detail| to.serialize_entry("detail", detail))
    }
}
by_fields!(Refusal);

impl Detail {
    fn cut(self) -> Self {
        const MAX: usize = REFUSAL_DETAIL_BYTES_MAX;
        match self {
            Self::Present(PresentDetail { text }) => Self::Present(PresentDetail { text: text.cut(MAX) }),
            Self::Answered(AnsweredDetail { mail, text }) => Self::Answered(AnsweredDetail { mail, text: text.cut(MAX) }),
            // (its beginning isn't JSON any more, so it becomes a text, in which each " and \\ takes two bytes)
            Self::App(AppErrorDetail { data }) if data.text().len() > MAX => Self::App(AppErrorDetail { data: Json::of(&cut(data.text().into(), MAX / 2 - 1)).expect("a short text") }),
            Self::App(_) | Self::Quota(_) | Self::Room(_) | Self::Choice(_) | Self::Held(_) => self,
        }
    }
}

impl Refusal {
    /// # Panics
    /// If a setting can lift this code: say which, with `liftable`.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        assert!(!code.liftable(), "{code} has to name its setting");
        Self { code, message: cut(message.into(), REFUSAL_BYTES_MAX), lift: None, detail: None }
    }
    pub fn liftable(code: Liftable, message: impl Into<String>, lift: Lift) -> Self {
        Self { code: code.into(), message: cut(message.into(), REFUSAL_BYTES_MAX), lift: Some(Box::new(lift)), detail: None }
    }
    pub fn with(self, detail: Detail) -> Self {
        Self { detail: Some(Box::new(detail.cut())), ..self }
    }
    /// The same in other words.
    pub fn in_words(self, message: impl Into<String>) -> Self {
        Self { message: cut(message.into(), REFUSAL_BYTES_MAX), ..self }
    }
    /// That it was refused and with which code, for whoever may not hear more. Its setting isn't told either: it can name a
    /// project.
    pub fn only_code(&self) -> Self {
        Self { code: self.code, message: "It was refused.".into(), lift: None, detail: None }
    }
    pub fn code(&self) -> ErrorCode {
        self.code
    }
    pub fn message(&self) -> &str {
        &self.message
    }
    pub fn lift(&self) -> Option<&Lift> {
        self.lift.as_deref()
    }
    pub fn detail(&self) -> Option<&Detail> {
        self.detail.as_deref()
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}
impl std::error::Error for Refusal {}

impl HasIds for Refusal {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.lift.each_id(see);
        self.detail.each_id(see);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        caller::AgentRole,
        command::{CommandName::AppRestart, desk::PolicySet},
        id::ProjectId,
        policy::{Capability, Decision, PolicyCapability, PolicyChange, PolicyReach, Reach, SettingRef},
        sample::{Sample, Source},
        which::{Place, Yes},
    };

    impl Sample for Refusal {
        fn sample(from: &mut Source) -> Self {
            let refusal = if bool::sample(from) {
                Self::liftable(Sample::sample(from), String::sample(from), Sample::sample(from))
            } else {
                Self::new(from.one_of(&[ErrorCode::NotFound, ErrorCode::Internal]), String::sample(from))
            };
            Self { detail: Sample::sample(from), ..refusal }
        }
    }

    #[test]
    fn every_code_has_a_next_step_that_can_be_followed() {
        for code in ErrorCode::ALL {
            let (say, commands) = (code.next_step().say, code.next_step().commands());
            assert!(say.len() > 15 && say.ends_with('.') && !say.contains('\n'), "{code}: {say}");
            assert_eq!(names::pieces(say).iter().filter(|piece| !matches!(piece, Piece::Text(_))).count(), commands.len(), "{code} names something else than commands: {say}");
            let text = code.next_step().text(|command| Some(format!("`deckhand {command}`")));
            assert!(!text.contains(['{', '}']) && commands.iter().all(|command| text.contains(command.as_str())), "{code}: {text}");
        }
        assert_eq!(ErrorCode::Conflict.next_step().text(|c| Some(c.to_string())), "Compare with doc.compare. Then keep yours with doc.keep, or take the file's with doc.reload.");
        // What this reader can't do is the user's to do, and the rest stays.
        let without_restart = ErrorCode::AppNotResponding.next_step().text(|c| (c != AppRestart).then(|| c.to_string()));
        assert_eq!(without_restart, "See what it said last with app.events. Ask the user to start an app tab's program again.");
    }

    #[test]
    fn what_a_setting_can_lift_is_left_to_the_user() {
        for code in Liftable::ALL {
            let next = ErrorCode::from(*code).next_step();
            assert!(matches!(next.then, Then::AskUser | Then::Stop), "{code:?} mustn't invite another try");
        }
        assert_eq!(ErrorCode::UserOnly.next_step().then, Then::Stop);
        assert!(!ErrorCode::UserOnly.liftable());
    }

    fn lift() -> Lift {
        Lift {
            setting: SettingRef::Policy(PolicySet {
                change: PolicyChange::Capability(PolicyCapability { role: AgentRole::TabAgent, capability: Capability::AppTabs, decision: Decision::Ask }),
                place: Place::Project(ProjectId::here(2)),
            }),
            also: vec![SettingRef::Policy(PolicySet { change: PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::LinkedProjects }), place: Place::Default(Yes) })],
            capability: Some(Capability::AppTabs),
        }
    }

    #[test]
    fn a_setting_is_named_exactly_when_one_can_lift_it() {
        let refusal = Refusal::liftable(Liftable::NotPermitted, "App tabs are off for agents here.", lift());
        let json = serde_json::to_value(&refusal).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "code": "not_permitted", "message": "App tabs are off for agents here.",
                "lift": { "setting": { "kind": "policy", "change": { "kind": "capability", "role": "tab_agent", "capability": "app_tabs", "decision": "ask" }, "place": { "project": "prj_2" } },
                    "also": [{ "kind": "policy", "change": { "kind": "reach", "role": "tab_agent", "reach": "linked_projects" }, "place": { "default": true } }], "capability": "app_tabs" } })
        );
        for code in ErrorCode::ALL {
            let mut json = json.clone();
            json["code"] = code.as_str().into();
            let read: Refusal = serde_json::from_value(json).unwrap();
            assert_eq!((read.code(), read.lift().is_some()), (*code, code.liftable()));
        }
        // (read as if it named none: a later build may have a setting that this one doesn't know)
        let gone = serde_json::json!({ "code": "not_permitted", "message": "", "lift": { "setting": { "kind": "setting", "name": "no_such" }, "also": [] } });
        assert_eq!(serde_json::from_value::<Refusal>(gone).unwrap().lift(), None);
    }

    /// Whoever makes one, and whatever they put in: it fits a frame many times over, and is read as it was sent.
    #[test]
    fn a_refusal_is_never_large() {
        let long = "\u{1}ä".repeat(1 << 20);
        let text = || Text::new("\"ä".repeat(1 << 20)).unwrap();
        let data = AppErrorDetail { data: Json::of(&"\"\\".repeat(200 << 10)).unwrap() };
        let details = [Detail::Present(PresentDetail { text: text() }), Detail::Answered(AnsweredDetail { mail: MailId::here(1), text: text() }), Detail::App(data)];
        let plain = [Refusal::new(ErrorCode::NotFound, long.clone()), Refusal::liftable(Liftable::NotPermitted, long.clone(), lift())];
        let with = details.map(|detail| Refusal::new(ErrorCode::NotFound, long.clone()).with(detail));
        for refusal in plain.into_iter().chain(with) {
            assert!(refusal.message().len() <= REFUSAL_BYTES_MAX && refusal.message().ends_with('…'));
            let sent = serde_json::to_vec(&refusal).unwrap();
            assert!(sent.len() <= 6 * (REFUSAL_BYTES_MAX + REFUSAL_DETAIL_BYTES_MAX), "{} bytes", sent.len());
            assert_eq!(serde_json::from_slice::<Refusal>(&sent).unwrap(), refusal);
        }
    }

    #[test]
    #[should_panic(expected = "has to name its setting")]
    fn a_liftable_refusal_without_a_setting_cant_be_made() {
        let _ = Refusal::new(ErrorCode::OutOfReach, "");
    }

    #[test]
    fn a_code_of_a_later_build_is_still_a_refusal() {
        let refusal: Refusal = serde_json::from_str(r#"{"code":"from_the_future","message":"No."}"#).unwrap();
        assert_eq!((refusal.code(), refusal.message()), (ErrorCode::Unrecognised, "No."));
    }
}
