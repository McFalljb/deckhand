//! What this window asks of the core, and for whom. Each command has one end, and whoever asked for it hears that, once the
//! screens show what it did.

use deckhand_protocol::command::CommandName;
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::id::{AskId, RequestId, StoreEpoch};
#[cfg(unix)]
use deckhand_session::LinkIs;
use deckhand_session::{End, WhyNot};

use super::*;
#[cfg(unix)]
use crate::surfaces::pane_sizes;

/// What a command was sent for, beside what it does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum After {
    /// Only that it wasn't done is said.
    Nothing,
    /// Something in a tab asked for it, and hears how it ended.
    Of(Whose),
    /// It is shown already ([`optimistic_open`]): if it isn't done, it is closed again.
    Opened([&'static str; 2]),
    /// The project of the folder that Deckhand was started with.
    Launch { dir: String, claude: bool },
    /// The epoch this protected reset compared against.
    Reset(deckhand_protocol::number::Count),
    /// Only the protected chooser may leave recovery, after this exact state arrives.
    Look(reset::Selection),
    /// The user answered in protected chrome.
    Decision { ticket: Ticket, text: Option<String> },
    /// A notification answer stays here for Copy Reply until delivery is known.
    Reply { text: String, working: bool },
    /// A script waits for its end, by this number of its own.
    Script(u64),
    /// The same of a scene's.
    #[cfg(all(feature = "test-hooks", unix))]
    Scene(u64),
}

pub(super) struct Asked {
    pub after: After,
    pub name: CommandName,
    /// It ends the core, and the user gave the job up that is written.
    given_up: bool,
    /// Whose ids are in its reply. `None`: it wasn't sent.
    store: Option<StoreEpoch>,
    at: Instant,
    /// The core answered, though its end may still come.
    answered: bool,
    /// The tab that the user closes by it.
    closes: Option<TabId>,
}

impl DeckhandApp {
    /// For a script of `by`, that waits for the end of its `request`.
    pub fn asks_for(&mut self, request: u64, by: deckhand_shell::Origin, command: Command, cx: &mut Context<Self>) {
        if matches!(command, Command::ProposalApprove(_) | Command::ProposalDismiss(_)) {
            return self.review_proposal(command, by, Some(request), cx);
        }
        self.asks(command, by, After::Script(request), cx);
    }
    /// Both a shortcut and a panel's command ask the user about the core's own proposal. Never replace another review.
    pub(super) fn review_proposal(&self, command: Command, by: Origin, request: Option<u64>, cx: &mut Context<Self>) {
        self.in_window(cx, move |this, window, cx| {
            let shell = this.shell.read(cx);
            if this.is_live()
                && !this.prompting(cx)
                && !matches!(by, Origin::Mod(_))
                && let Some(core) = shell.shown().core()
                && let Some(row) = this.now(cx).proposal(&command).cloned()
            {
                let review = crate::protected::ProposalReview { row, command, core, by, request };
                let _ = this.layer.update(cx, |layer, cx| layer.open(Prompt::Proposal(Box::new(review)), window, cx));
            } else if let Some(request) = request {
                this.ends(request, refused(ErrorCode::NotNow, "This proposal cannot be reviewed now."), cx);
            }
        });
    }
    /// A scene's step, as the user.
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn plays(&mut self, step: u64, command: Command, cx: &mut Context<Self>) {
        self.asks(command, deckhand_shell::Origin::Bundled, After::Scene(step), cx);
    }
    /// A script's request is over, and no core heard of it.
    pub fn ends(&mut self, request: u64, end: impl Into<deckhand_shell::End>, cx: &mut Context<Self>) {
        self.shell.update(cx, |shell, _| shell.ended(request, end));
    }
    /// The user's own command.
    pub(super) fn command(&mut self, command: impl Into<Command>, after: After, cx: &mut Context<Self>) {
        self.asks(command.into(), deckhand_shell::Origin::Bundled, after, cx);
    }

    pub(super) fn asks(&mut self, command: Command, by: deckhand_shell::Origin, after: After, cx: &mut Context<Self>) {
        let given_up = ends_core(&command) && self.job_form(cx).given_up;
        let closes = if let (Command::TabClose(it), false) = (&command, matches!(by, deckhand_shell::Origin::Mod(_))) { Some(it.tab) } else { None };
        if let Some(tab) = closes {
            self.with_tabs(cx, |tabs, views, _| tabs.closing(tab, views));
        }
        let mut asked = Asked { after, name: command.name(), given_up, store: None, at: Instant::now(), answered: false, closes };
        let Some(id) = self.sends(command) else { return self.is_over(asked, End::NotRun(WhyNot::Offline), cx) };
        asked.store = Some(id.epoch);
        self.askers.asks(id, by);
        self.asked.insert(id, asked);
        self.follow_deciding(cx);
    }
    #[cfg(unix)]
    fn sends(&mut self, mut command: Command) -> Option<RequestId> {
        let shows_tabs = self.surfaces.is_some();
        let core = self.core.as_mut()?;
        if let Some((size, pane)) = pane_sizes::wants_size(&mut command).filter(|_| shows_tabs) {
            let (first, its) = core.sizes.starts_in(pane);
            *size = Some(its);
            first.into_iter().for_each(|panes| core.session.borrow_mut().panes(panes));
        }
        Some(core.session.borrow_mut().ask(command))
    }
    #[cfg(not(unix))]
    fn sends(&mut self, _: Command) -> Option<RequestId> {
        None
    }

    /// The promise still waits for `finished`. Even if the view came first, it now names its script.
    pub(super) fn is_asked(&mut self, id: RequestId, ask: AskId, cx: &mut Context<Self>) {
        self.askers.is_asked(id, ask);
        let Some(asked) = self.asked.get_mut(&id) else { return };
        heard(asked, &self.shell, cx);
        self.show_questions(cx);
    }

    fn question(&self, ticket: Ticket, what: &Question) -> Prompt {
        let who = match what {
            Question::Confirm(id, ..) => self.askers.whose(*id).cloned().map(origin_of).unwrap_or_else(|| crate::protected::Origin::Caller("This window (source unknown)".into())),
            _ => crate::protected::Origin::Bundled,
        };
        Prompt::of(ticket, what, who)
    }

    pub(super) fn decide(&mut self, answer: &Answer, cx: &mut Context<Self>) {
        let Some(ticket) = answer.prompt().ticket() else { return };
        let current = self.questions.offers().any(|(t, q)| t == ticket && &self.question(t, q) == answer.prompt());
        let text = answer.reply();
        if !self.is_live() || !current || !self.questions.sent(ticket) {
            if let Some(text) = text {
                self.reply_failed(text, "The question changed or closed.", cx);
            }
            self.show_questions(cx);
            return;
        }
        match answer.command() {
            Some(command) => self.command(command, After::Decision { ticket, text }, cx),
            None => self.questions.dismiss(ticket),
        }
    }

    /// No queued draw can restore a question that has since ended or changed hands.
    pub(super) fn show_questions(&self, cx: &mut Context<Self>) {
        self.in_window(cx, |this, window, cx| {
            let prompts = this.questions.offers().filter(|_| this.is_live()).map(|(t, q)| this.question(t, q)).collect();
            let waits = matches!(this.connection, ConnectionState::Reconnecting(_));
            if let Ok(Some(text)) = this.layer.update(cx, |layer, cx| layer.sync(prompts, waits, window, cx)) {
                this.reply_failed(text, "The plugin's question changed or closed.", cx);
            }
            this.follow_deciding(cx);
        });
    }

    /// The panel can request a review by name. No description or answer from it counts.
    pub fn review(&mut self, request: u64, name: &Value, cx: &mut Context<Self>) {
        if self.is_live()
            && let Some(id) = name.as_str().and_then(|s| s.parse().ok())
            && self.questions.request(id, self.shell.read(cx).views())
        {
            self.show_questions(cx);
            self.ends(request, deckhand_shell::End::Ok(json!({})), cx);
        } else {
            self.ends(request, refused(ErrorCode::NotNow, "No version of that plugin is waiting for review."), cx);
        }
    }

    pub(super) fn has_ended(&mut self, id: RequestId, end: End, cx: &mut Context<Self>) {
        self.askers.ended(id);
        if self.questions.offers().next().is_some() {
            self.show_questions(cx);
        }
        // A local refusal frees no slot. Retry only when the session actually drained
        // a request, including one owned by a tab rather than this table.
        if self.reset_waits_for_room && !matches!(end, End::NotRun(_)) {
            self.reset_waits_for_room = false;
            self.sync_reset(cx);
        }
        let Some(mut asked) = self.asked.remove(&id) else { return };
        if !matches!(end, End::NotRun(_) | End::Unknown(None)) {
            heard(&mut asked, &self.shell, cx);
        }
        self.is_over(asked, end, cx);
        self.follow_deciding(cx);
    }

    fn is_over(&mut self, asked: Asked, end: End, cx: &mut Context<Self>) {
        if TEST_HOOKS {
            eprintln!("deckhand: {} {}", asked.name.as_str(), said(&end).unwrap_or_else(|| "ok".into()));
        }
        let why = said(&end);
        if asked.given_up && why.is_some() {
            self.draft_counts(cx);
        }
        if let Some(tab) = asked.closes.filter(|_| why.is_some()) {
            self.with_tabs(cx, |tabs, _, _| tabs.close_cancelled(tab));
        }
        match asked.after {
            After::Reply { text, working } => {
                return match why {
                    Some(why) => self.reply_failed(text, &why, cx),
                    None => self.toast(Tone::Success, if working { "Reply queued for the end of the turn" } else { "Reply sent" }, cx),
                };
            }
            After::Look(expected) => {
                if matches!(end, End::Done { .. } | End::AlreadyDone) {
                    self.acknowledged_look = Some(expected);
                    self.finish_look(cx);
                }
            }
            After::Reset(sent) => {
                if matches!(end, End::NotRun(WhyNot::TooMany)) {
                    self.reset_waits_for_room = true;
                    return;
                }
                // A concurrent change may have advanced the epoch while this request was in flight.
                if self.look_epoch(cx).is_some_and(|now| now > sent) {
                    self.sync_reset(cx);
                    if matches!(&end, End::Refused(why) if why.code() == ErrorCode::Stale) {
                        return;
                    }
                }
            }
            After::Decision { ticket, text } => {
                if let Some(why) = &why {
                    self.questions.failed(ticket);
                    self.show_questions(cx);
                    if let Some(text) = text {
                        return self.reply_failed(text, why, cx);
                    }
                }
            }
            After::Of(whose) => {
                let end = why.map_or(Ok(if let End::Done { reply, .. } = end { Some(reply) } else { None }), Err);
                self.with_tabs(cx, |tabs, _, cx| tabs.ended(whose, end, cx));
                return;
            }
            After::Script(request) => return self.ends(request, end, cx),
            #[cfg(all(feature = "test-hooks", unix))]
            After::Scene(id) => return self.script.heard(id, deckhand_shell::End::from(end).json(asked.name.as_str())),
            After::Launch { dir, claude } => return self.launch_added(dir, claude, asked.store, &end, cx),
            After::Opened(flags) if why.is_some() => {
                let closed = flags.map(|flag| (flag.to_owned(), Value::Null)).into_iter().collect();
                self.shell.update(cx, |shell, cx| shell.set_ui(closed, cx));
            }
            // A report is about a particular run. Quarantine or revocation can win
            // this race before the window sees the corresponding view.
            After::Nothing if asked.name == CommandName::PluginReport && matches!(&end, End::Refused(r) if r.code()==ErrorCode::Stale) => return,
            After::Nothing | After::Opened(_) => {}
        }
        if let Some(why) = why {
            self.toast(Tone::Danger, why, cx);
        }
    }

    fn launch_added(&mut self, dir: String, claude: bool, store: Option<StoreEpoch>, end: &End, cx: &mut Context<Self>) {
        let project = if let End::Done { reply, .. } = end { serde_json::to_value(reply).ok().and_then(|it| it["project"].as_str()?.parse().ok()) } else { None };
        self.launch = match (project.zip(store), end) {
            (Some((project, store)), _) => Launch::Start { dir, store, project, claude },
            // (once there is a link again: the project is found if it was added)
            (None, End::NotRun(WhyNot::Offline | WhyNot::LinkLost) | End::Unknown(None)) => Launch::Add { dir, claude },
            // nothing starts, and never a session in whichever project was chosen before
            (None, _) => {
                let why = format!("{dir}: {}", said(end).unwrap_or_else(|| "it is there, and Deckhand can't tell which project it is".into()));
                eprintln!("Deckhand: {why}");
                self.toast(Tone::Danger, why, cx);
                Launch::None
            }
        };
        self.launch_goes_on(cx);
    }

    /// What Deckhand was started with goes on as far as it can now.
    pub(super) fn launch_goes_on(&mut self, cx: &mut Context<Self>) {
        #[cfg(unix)]
        if self.core.as_ref().is_some_and(|core| *core.session.borrow().link() != LinkIs::Live) {
            return;
        }
        if !self.is_live() {
            return;
        }
        let now = self.shell.read(cx).shown().core().map(|core| core.store);
        match std::mem::take(&mut self.launch) {
            Launch::None => {}
            // (another store has that number for something else)
            Launch::Start { dir, store, claude, .. } if Some(store) != now => {
                self.launch = Launch::Add { dir, claude };
                self.launch_goes_on(cx);
            }
            Launch::Add { dir, claude } => self.command(commands::command(json!({ "type": "project.add", "what": { "kind": "folder", "folder": dir } })), After::Launch { dir, claude }, cx),
            Launch::Start { dir, store, project, claude } => match launch_command(project, claude, self.shell.read(cx).views().start.as_ref()) {
                Some(command) => self.command(command, After::Nothing, cx),
                None => self.launch = Launch::Start { dir, store, project, claude },
            },
        }
    }
}

/// How long the core took to answer.
fn heard(asked: &mut Asked, shell: &Entity<Shell>, cx: &App) {
    if std::mem::replace(&mut asked.answered, true) {
        return;
    }
    match asked.after {
        After::Script(request) => shell.read(cx).answered(request),
        _ => shell.read(cx).command_took(asked.name.as_str(), asked.at.elapsed()),
    }
}

/// Why it wasn't done, in words. `None`: it was.
fn said(end: &End) -> Option<String> {
    Some(match end {
        End::Done { .. } | End::AlreadyDone => return None,
        End::Refused(refusal) => refusal.message().to_string(),
        End::NotRun(WhyNot::Offline | WhyNot::LinkLost) => format!("{NO_CORE}: nothing was done"),
        End::NotRun(WhyNot::TooLarge) => "That is too much at once: nothing was done".into(),
        End::NotRun(WhyNot::TooMany) => "Deckhand still waits for too much else: nothing was done".into(),
        End::Unknown(Some(refusal)) => format!("It may have been done, all or in part: {}", refusal.message()),
        End::Unknown(None) => "The link to the background core was lost: it may have been done, all or in part".into(),
    })
}

/// A new session in the project. `None`: it isn't known yet which harnesses there are.
pub(super) fn launch_command(project: ProjectId, claude: bool, start: Option<&StartView>) -> Option<Command> {
    let session = |harness: &str| commands::command(json!({ "type": "agent.start", "harness": harness, "place": { "kind": "session", "project": project } }));
    if claude {
        return Some(session("claude"));
    }
    let start = start?;
    let rows = start.projects.iter().find(|one| one.project == project).map_or(&start.everywhere, |one| &one.rows);
    if rows.is_empty() || rows.iter().any(|row| row.state == StartState::Looking) {
        return None;
    }
    let ready = |harness: &&str| rows.iter().any(|row| row.harness.as_str() == *harness && row.state == StartState::Ready);
    Some(session(["pi", "claude", "codex", "copilot"].into_iter().find(ready).unwrap_or("pi")))
}

pub(super) fn refused(code: ErrorCode, why: &str) -> deckhand_shell::End {
    Refusal::new(code, why).into()
}
