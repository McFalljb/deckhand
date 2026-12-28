//! Atlas: its own session, prompt/guide lifecycle, model selection, fork recovery, launch-bound input, unread count and view.

mod fork;
mod input;
mod model;
mod prompt;
#[cfg(test)]
mod proofs;

use std::time::Duration;

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::ActivityState,
    agent::{Fact, TurnEnd},
    authority::{Is, Target},
    caller::{AgentRole, Caller, Placement},
    command::desk::{AtlasSetModel, AtlasSetName, AtlasShow, AtlasStart, Done, FolderKind, NoticeKind, SessionReply},
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId, SessionId, TabId},
    message::{CallWhat, Notify},
    policy::Reach,
    settings::NoticeSound,
    text::{HarnessId, Line},
    version::Release,
    view::{AtlasView, Mark},
};
use serde::{Deserialize, Serialize};

use crate::{
    activity::{self, Title},
    engine::{
        Cx, GivenUp, Handle, LinkId, Now, On, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{Last, Over},
        },
        links, on,
    },
    harness::{self, Chosen, Saw, Talk, Wish},
    launch::{self, Owner},
    ledger, memory,
    model::{
        Domain, Model,
        place::{Place, Words},
        rows::state,
    },
    policy::StartedBy,
    sessions::{self, AgentLaunch, Change, Front, Its, Kind, LaunchAgent, Sessions, Side, Tab, To},
    settings::{self, Settings},
    terminal,
    views::See,
    workspace::OpenIn,
};

pub use fork::{ForkDecision, PI_FORK_MIN_PI, check_unwritten_fork, fork_id, header_cwd, plan_fork, session_file_in, session_id_from_name};
pub use input::{PASTE_WAIT, PI_MODEL_SELECT_KEY, PICKER_WAIT, SessionFacts, bracketed_paste_bytes, format_session_info};
pub use model::{DEFAULT_NAME, MODEL_MAX_BYTES, NAME_MAX_BYTES, last_model_change, model_arg, should_pass_model, validate_model, validate_name};
#[cfg(test)]
use prompt::ATLAS_PROMPT_OLD_STARTERS;
pub use prompt::{
    ATLAS_GUIDE, ATLAS_GUIDE_FILE, ATLAS_PROMPT_FILE, ATLAS_PROMPT_STARTER, PromptPrepared, atlas_cwd, atlas_files_dir, atlas_frontmatter, extra_args, format_date_ymd, format_iso_utc, install_guide,
    is_old_starter, prepare_prompt, split_frontmatter,
};

/// Minimum interval between non-urgent background OS completion notifications.
/// A new dialog (`NeedsUser`) bypasses this gap.
pub const NOTIFY_GAP: Duration = Duration::from_secs(5);

const START_WAIT: Duration = Duration::from_secs(30);
const START_END_KEY: &str = "atlas_start";

/// Persisted Atlas configuration and main-Chat binding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Config {
    #[serde(default = "default_name")]
    name: Line,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thinking: Option<Line>,
    /// The `--model` value that Pi actually acknowledged on its first status report.
    /// Until Pi reports, restarts re-apply the configured model; after Pi reports,
    /// subsequent resumes omit `--model` so in-Pi `/model` picks survive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_applied: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversation: Option<ConversationId>,
    /// Old session file path while a fork copy has not yet been confirmed on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_fork_from: Option<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    main_tab: Option<TabId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    main_agent: Option<AgentId>,
}

fn default_name() -> Line {
    Line::cleaned(DEFAULT_NAME)
}

impl Default for Config {
    fn default() -> Self {
        Self { name: default_name(), model: None, thinking: None, model_applied: None, conversation: None, pending_fork_from: None, main_tab: None, main_agent: None }
    }
}

state! {
    pub struct Atlas {
        config: Kept<(), Config> = "atlas",
        /// Unread count owned exclusively by Atlas's main Chat tab.
        unread: Live<(), u32>,
        /// Old session file whose fork failed in this run: resumed without re-forking until next core.
        fork_skip: Live<(), Place>,
        /// Monotonic launch generation of Atlas's main Chat process.
        launch_gen: Live<(), u64>,
        /// Active child key of Atlas's main Chat process for the current `launch_gen`.
        active_child: Live<(), ChildKey>,
        /// Monotonic timestamp when the current main Chat launch started.
        launch_started: Live<(), Moment>,
        /// Present once Pi has reported at least one status for the current launch.
        status_seen: Live<(), ()>,
        /// Launch-bound pending model picker.
        picker: Live<(), input::PendingPicker>,
        /// Launch-bound pending draft paste.
        draft: Live<(), input::PendingDraft>,
        /// Monotonic timestamp of last background OS notification sent by Atlas.
        last_notify: Live<(), Moment>,
        /// Window link(s) currently in front (focused and not hidden).
        window_front: Live<LinkId, ()>,
        /// Warning about Atlas's prompt/notes folder, shown in `AtlasView.notes_problem`.
        notes_problem: Live<(), Line>,
        /// Latest model/thinking seen from Pi status or session JSONL.
        session_model: Live<(), (Line, Option<Line>)>,
        /// Non-empty while an `AtlasStart` is in flight so concurrent starts coalesce.
        starting: Live<(), UnitNo>,
        /// Optional harness override for deterministic tests before the W4-E Pi adapter lands.
        harness_override: Live<(), HarnessId>,
    }
}

#[derive(Debug)]
pub enum News {}

#[derive(Debug, Clone, PartialEq)]
struct LaunchInfo {
    pub tab: TabId,
    pub agent: AgentId,
    pub child: ChildKey,
    pub launch_gen: u64,
    pub started_at: Moment,
    pub status_seen: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct IgnoreCall;
impl Step for IgnoreCall {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<Done, Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}
impl Unasked for IgnoreCall {}

fn config(model: &Model) -> Config {
    model[Atlas].config.get(&()).cloned().unwrap_or_default()
}

fn atlas_name(model: &Model) -> String {
    config(model).name.as_str().to_owned()
}

/// Returns live launch info for Atlas's currently running main Chat process, if any.
fn main_launch(model: &Model) -> Option<LaunchInfo> {
    let cfg = config(model);
    let (tab, agent) = (cfg.main_tab?, cfg.main_agent?);
    let tab_row = model[Sessions].tab(tab).ok()?;
    let child = model[Atlas].active_child.get(&()).copied().or_else(|| tab_row.child.and_then(ChildKey::new))?;
    if launch::may_run(model, child) != launch::MayRun::Yes {
        return None;
    }
    let launch_gen = model[Atlas].launch_gen.get(&()).copied().unwrap_or(0);
    let started_at = model[Atlas].launch_started.get(&()).copied()?;
    let status_seen = model[Atlas].status_seen.get(&()).is_some();
    Some(LaunchInfo { tab, agent, child, launch_gen, started_at, status_seen })
}

/// Ensures Atlas's session is open and focuses Atlas's main Chat tab with the keyboard.
fn focus_atlas_chat(cx: &mut Cx<'_>) {
    let session = sessions::atlas_session(cx.model).unwrap_or_else(|| sessions::begin(cx, true));
    let _ = sessions::shows_atlas(cx, true);
    if let Some(tab) = config(cx.model).main_tab
        && cx.model[Sessions].tab(tab).is_ok()
    {
        let _ = sessions::change(cx, session, Change::Show { tab, keys: true });
    }
}

fn is_window_link(model: &Model, link: LinkId) -> bool {
    model.engine.links().find(|(id, _)| **id == link).is_some_and(|(_, it)| matches!(it.caller, Some(Caller::UserHere {})))
}

fn window_is_in_front(model: &Model) -> bool {
    model[Atlas].window_front.iter().next().is_some()
}

fn send_background_notify(cx: &mut Cx<'_>, kind: NoticeKind, body: &str, urgent: bool) {
    if !cx.model[Settings].atlas_notifies() {
        return;
    }
    if window_is_in_front(cx.model) {
        return;
    }
    let now = cx.now().mono;
    if !urgent
        && let Some(last) = cx.model[Atlas].last_notify.get(&())
        && now.since(*last) < NOTIFY_GAP
    {
        return;
    }
    cx.model[Atlas].last_notify.insert((), now);
    let cfg = config(cx.model);
    let session = sessions::atlas_session(cx.model);
    let sound = if urgent { cx.model[Settings].notifies(NoticeKind::Waiting).sound } else { NoticeSound::None };
    let notify = Notify {
        kind,
        title: cfg.name,
        body: Line::cleaned(body),
        shown: true,
        in_front: false,
        sound,
        session,
        tab: cfg.main_tab,
        job: None,
        agent: cfg.main_agent,
        ask: None,
        item: None,
        rev: None,
    };
    let _ = cx.begin(on::call(None, CallWhat::Notify(notify)), IgnoreCall);
}

#[derive(Debug, Clone, PartialEq)]
struct CheckForkRollback {
    session_dir: Place,
    current_id: String,
    pending_fork_from: Place,
}

impl Work for CheckForkRollback {
    type Made = Option<(String, Place)>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);

    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        Ok(fork::check_unwritten_fork(outside.files(), &self.session_dir, Some(&self.current_id), Some(&self.pending_fork_from)))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct ApplyForkRollback {
    generation: u64,
    target: ConversationId,
    expected_from: Place,
}

impl Step for ApplyForkRollback {
    type Came = Option<(String, Place)>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let Ok(Some((old_id, old_path))) = came else {
            return Ok(Done {}.into());
        };
        let mut cfg = config(cx.model);
        if cx.model[Atlas].launch_gen.get(&()) != Some(&self.generation) || cfg.conversation.as_ref() != Some(&self.target) || cfg.pending_fork_from.as_ref() != Some(&self.expected_from) {
            return Ok(Done {}.into());
        }
        cfg.pending_fork_from = None;
        cfg.conversation = ConversationId::named(&old_id).ok();
        cx.model[Atlas].config.insert((), cfg);
        cx.model[Atlas].fork_skip.insert((), old_path);
        Ok(Done {}.into())
    }
}
impl Unasked for ApplyForkRollback {}

impl Domain for Atlas {
    fn start(cx: &mut Cx<'_>) {
        // Reconcile persisted main_tab/main_agent if session/tab no longer exists.
        let mut cfg = config(cx.model);
        let mut changed = false;
        if let Some(tab) = cfg.main_tab
            && cx.model[Sessions].tab(tab).is_err()
        {
            cfg.main_tab = None;
            cfg.main_agent = None;
            changed = true;
        }
        if changed {
            cx.model[Atlas].config.insert((), cfg);
        }
    }

    fn next(model: &Model, now: Now) -> Option<Moment> {
        input::next(model, now.mono)
    }

    fn due(cx: &mut Cx<'_>) {
        input::due(cx);
    }

    fn hear(cx: &mut Cx<'_>, news: &crate::model::News) {
        // 1. Track window focus state for background notifications and clearing unread.
        if let Some(settings::News::Front { link, front }) = news.of()
            && is_window_link(cx.model, *link)
        {
            if *front {
                cx.model[Atlas].window_front.insert(*link, ());
            } else {
                cx.model[Atlas].window_front.remove(link);
            }
        }
        if let Some(links::News::Went(link)) = news.of() {
            cx.model[Atlas].window_front.remove(link);
        }

        // 2. Only seeing Chat itself, or marking everything read, clears this count.
        if matches!(news.of(), Some(sessions::News::SawAll)) || matches!(news.of(), Some(sessions::News::Saw(tab)) if config(cx.model).main_tab == Some(*tab)) {
            cx.model[Atlas].unread.remove(&());
        }

        // 3. Tab closed: ONLY Atlas's main Chat tab affects Atlas state; dynamic tabs are isolated.
        if let Some(sessions::News::TabClosed(tab)) = news.of()
            && config(cx.model).main_tab == Some(*tab)
        {
            let name = atlas_name(cx.model);
            input::drop_for_launch(cx, &format!("{name}'s tab closed"));
            let mut cfg = config(cx.model);
            cfg.main_tab = None;
            cfg.main_agent = None;
            cx.model[Atlas].config.insert((), cfg);
            cx.model[Atlas].unread.remove(&());
            cx.model[Atlas].active_child.remove(&());
            cx.model[Atlas].status_seen.remove(&());
            return;
        }

        // 4. Main Chat child launched / replaced (e.g., AgentRestart or AgentReload).
        if let Some(launch::News::Runs { child, .. }) = news.of()
            && let Some(main_agent) = config(cx.model).main_agent
            && harness::started(cx.model, main_agent).is_some_and(|its| its.child == *child)
        {
            let prev = cx.model[Atlas].active_child.get(&()).copied();
            if prev != Some(*child) {
                let name = atlas_name(cx.model);
                if prev.is_some() {
                    input::drop_for_launch(cx, &format!("{name}'s pi started over"));
                }
                let next_gen = cx.model[Atlas].launch_gen.get(&()).copied().unwrap_or(0) + 1;
                let now = cx.now().mono;
                cx.model[Atlas].launch_gen.insert((), next_gen);
                cx.model[Atlas].active_child.insert((), *child);
                cx.model[Atlas].launch_started.insert((), now);
                cx.model[Atlas].status_seen.remove(&());
            }
        }

        // 5. Main Chat exit: drop pending picker/draft and run fork rollback check.
        // Dynamic tabs in Atlas have different child keys and NEVER enter this branch.
        let exited_child = match news.of() {
            Some(terminal::News::Exited { child, .. }) => Some(*child),
            _ => match news.of() {
                Some(launch::News::Over { child, .. } | launch::News::Failed { child, .. }) => Some(*child),
                Some(launch::News::Gone(child)) => Some(*child),
                _ => None,
            },
        };
        if let Some(child) = exited_child
            && cx.model[Atlas].active_child.get(&()) == Some(&child)
        {
            let name = atlas_name(cx.model);
            input::drop_for_launch(cx, &format!("{name}'s pi exited"));
            cx.model[Atlas].active_child.remove(&());
            cx.model[Atlas].status_seen.remove(&());

            let cfg = config(cx.model);
            if let (Some(from), Some(conv)) = (cfg.pending_fork_from.clone(), cfg.conversation.clone())
                && let Some(session_dir) = cx.model.engine.data().inside("home")
            {
                let generation = cx.model[Atlas].launch_gen.get(&()).copied().unwrap_or_default();
                let _ = cx.begin(
                    on::work(CheckForkRollback { session_dir, current_id: conv.local.as_str().to_owned(), pending_fork_from: from.clone() }),
                    ApplyForkRollback { generation, target: conv, expected_from: from },
                );
            }
        }

        // 6. Activity status reports (Saw) for Atlas's main Chat ONLY.
        if let Some(activity::News::Saw { agent, seen }) = news.of()
            && config(cx.model).main_agent == Some(*agent)
        {
            let first_report = cx.model[Atlas].status_seen.get(&()).is_none();
            if first_report {
                cx.model[Atlas].status_seen.insert((), ());
                // A setting changed during boot belongs to the next launch. An omitted flag
                // leaves the last acknowledgement intact, so Pi's own picks survive resumes.
                let mut cfg = config(cx.model);
                let applied = harness::started(cx.model, *agent).and_then(|run| model::model_arg(run.applied.model.as_ref().map(|(m, _)| m), run.applied.thinking.as_ref().map(|(t, _)| t)));
                if applied.is_some() && cfg.model_applied != applied {
                    cfg.model_applied = applied;
                    cx.model[Atlas].config.insert((), cfg);
                }
            }
            for fact in &seen.facts {
                if let Fact::Model(model_fact) = fact {
                    let thinking = model_fact.thinking.clone().or_else(|| cx.model[Atlas].session_model.get(&()).and_then(|(_, t)| t.clone()));
                    cx.model[Atlas].session_model.insert((), (model_fact.model.clone(), thinking));
                }
            }
            if let Some(conv_fact) = &seen.conversation {
                let mut cfg = config(cx.model);
                if cfg.conversation.as_ref() != Some(&conv_fact.conversation) {
                    cfg.conversation = Some(conv_fact.conversation.clone());
                    cx.model[Atlas].config.insert((), cfg);
                }
            }
            let waiting = matches!(activity::does(cx.model, *agent).map(|(s, _)| s), Some(ActivityState::NeedsUser(_)));
            input::on_status(cx, waiting);
        }

        // 7. Activity state transitions (Changed) for Atlas's main Chat ONLY.
        // Dynamic tabs in Atlas never touch Atlas.unread or Atlas's OS notifications.
        if let Some(activity::News::Changed { agent, from, to }) = news.of()
            && config(cx.model).main_agent == Some(*agent)
        {
            let name = atlas_name(cx.model);
            let main_tab = config(cx.model).main_tab;
            let on_screen = main_tab.is_some_and(|tab| sessions::is_seen(cx.model, tab));
            let finished = matches!(from, ActivityState::Working(_) | ActivityState::WaitingOnBackground(_)) && matches!(to, ActivityState::Idle(_));
            let asks = !matches!(from, ActivityState::NeedsUser(_)) && matches!(to, ActivityState::NeedsUser(_));

            if finished && !on_screen {
                let cur = cx.model[Atlas].unread.get(&()).copied().unwrap_or(0);
                cx.model[Atlas].unread.insert((), cur.saturating_add(1));
            }

            if asks {
                input::drop_for_launch(cx, &format!("{name} is waiting for you"));
                send_background_notify(cx, NoticeKind::Waiting, &format!("{name} needs you"), true);
            } else if let (true, ActivityState::Idle(idle)) = (finished, to) {
                let (kind, body) = if idle.after == Some(TurnEnd::Failed) { (NoticeKind::Error, format!("{name} stopped with an error")) } else { (NoticeKind::Finished, format!("{name} finished")) };
                send_background_notify(cx, kind, &body, false);
            }
        }
    }

    fn check(model: &Model) {
        let cfg = config(model);
        assert!(!cfg.name.as_str().is_empty() && cfg.name.as_str().len() <= NAME_MAX_BYTES, "Atlas name invariant violated");
        if let Some(tab) = cfg.main_tab
            && let Ok(row) = model[Sessions].tab(tab)
        {
            assert!(model[Sessions].session(row.session).is_ok_and(|s| s.is_atlas()), "Atlas main_tab must live in Atlas's session");
            assert!(row.stays, "Atlas main_tab must stay pinned");
        }
        if let Some(picker) = model[Atlas].picker.get(&()) {
            assert_eq!(cfg.main_tab, Some(picker.tab), "pending picker must belong to Atlas's main tab");
        }
        if let Some(draft) = model[Atlas].draft.get(&()) {
            assert_eq!(cfg.main_tab, Some(draft.tab), "pending draft must belong to Atlas's main tab");
        }
    }
}

// ---- AtlasStart pipeline

enum StartResult {
    Ready(SessionReply),
    Wait(Box<On<SessionReply>>),
}

#[derive(Debug, Clone, PartialEq)]
struct PrepareAtlas {
    data: Place,
    home: Option<Place>,
    main_folder: Option<Place>,
    atlas_folder: Option<Place>,
    pi_agent_dir: Option<Place>,
    current_id: Option<String>,
    pending_fork_from: Option<Place>,
    fork_skip: Option<Place>,
    pi_version: Option<Release>,
    date_ymd: String,
    configured_model: Option<String>,
    applied_model: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct PreparedAtlas {
    cwd: Place,
    files_dir: Place,
    prepared: PromptPrepared,
    fork_decision: ForkDecision,
    model_flag: Option<String>,
    extra_args: Vec<String>,
    session_model: Option<(Line, Option<Line>)>,
}

impl Work for PrepareAtlas {
    type Made = PreparedAtlas;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(20);

    fn work(self, outside: &mut dyn Outside) -> Result<PreparedAtlas, Refusal> {
        let files = outside.files();
        let session_dir = self.data.inside("home").expect("short name");
        for dir in [&session_dir, &self.data.inside("atlas").expect("short name")] {
            if !prompt::ensure_dir(files, dir, self.home.as_ref()) {
                return Err(Refusal::new(ErrorCode::NotNow, "Atlas needs a safe data folder."));
            }
        }
        let cwd = prompt::atlas_cwd(files, self.main_folder.as_ref(), self.home.as_ref(), &self.data);
        let files_dir = prompt::atlas_files_dir(files, self.main_folder.as_ref(), self.home.as_ref(), &self.data);
        let prepared = prompt::prepare_prompt(files, &self.data, self.atlas_folder.as_ref(), &self.date_ymd);
        let guide_path = prompt::install_guide(files, &self.data, ATLAS_GUIDE);
        let fork_decision =
            fork::plan_fork(files, &session_dir, self.current_id.as_deref(), &cwd, self.main_folder.as_ref(), self.pending_fork_from.as_ref(), self.fork_skip.as_ref(), self.pi_version);
        let is_new_session = matches!(fork_decision, ForkDecision::New);
        let model_flag = model::should_pass_model(self.configured_model.as_deref(), self.applied_model.as_deref(), is_new_session);
        let extra_args = prompt::extra_args(files, None, self.pi_agent_dir.as_ref(), prepared.prompt_path.as_ref(), guide_path.as_ref());

        let resume_path = match &fork_decision {
            ForkDecision::Resume { path, .. } | ForkDecision::ResumeExistingCopy { path, .. } | ForkDecision::RevertToOld { old_path: path, .. } => Some(path),
            ForkDecision::Fork { old_path, .. } => Some(old_path),
            ForkDecision::New => None,
        };
        let session_model = resume_path.and_then(|path| {
            let size = files.at(path, Last::Itself).ok()?.is?.size;
            let limit = if size > model::SESSION_MODEL_TAIL_THRESHOLD as u64 { model::SESSION_MODEL_TAIL_WINDOW } else { model::SESSION_MODEL_TAIL_THRESHOLD };
            let read = files.read(path, limit, Over::Tail).ok()?;
            let bytes = if read.cut { &read.bytes[read.bytes.iter().position(|b| *b == b'\n')? + 1..] } else { &read.bytes };
            let (m, t) = model::last_model_change(bytes)?;
            Some((Line::cleaned(&m), t.map(|s| Line::cleaned(&s))))
        });

        Ok(PreparedAtlas { cwd, files_dir, prepared, fork_decision, model_flag, extra_args, session_model })
    }
}

fn target_harness(model: &Model) -> HarnessId {
    model[Atlas].harness_override.get(&()).cloned().unwrap_or_else(|| HarnessId::new("pi").expect("pi is a valid harness id"))
}

fn pi_agent_dir(model: &Model) -> Option<Place> {
    if let Some(raw) = launch::users_have(model, "PI_CODING_AGENT_DIR")
        && let Ok(place) = Place::new(raw)
    {
        return Some(place);
    }
    model.engine.home()?.inside(".pi/agent")
}

/// Begins (or joins an in-flight) Atlas start, returning `Ready` if already running or `Wait` for async completion.
fn start_atlas(cx: &mut Cx<'_>) -> Result<StartResult, Refusal> {
    let session = sessions::atlas_session(cx.model).unwrap_or_else(|| sessions::begin(cx, true));
    if let Some(info) = main_launch(cx.model) {
        return Ok(StartResult::Ready(SessionReply { session, tab: Some(info.tab) }));
    }
    if cx.model[Atlas].starting.get(&()).is_some() {
        return Ok(StartResult::Wait(Box::new(on::end_of(&START_END_KEY, START_WAIT))));
    }
    let unit = cx.unit();

    let cfg = config(cx.model);
    let harness_id = target_harness(cx.model);
    let pi_version = harness::installed(cx.model, &harness_id).and_then(|i| i.program.as_ref()?.version);
    let work = PrepareAtlas {
        data: cx.model.engine.data().clone(),
        home: cx.model.engine.home().cloned(),
        main_folder: harness::folder(cx.model, FolderKind::Main),
        atlas_folder: harness::folder(cx.model, FolderKind::Atlas),
        pi_agent_dir: pi_agent_dir(cx.model),
        current_id: cfg.conversation.as_ref().map(|c| c.local.as_str().to_owned()),
        pending_fork_from: cfg.pending_fork_from.clone(),
        fork_skip: cx.model[Atlas].fork_skip.get(&()).cloned(),
        pi_version,
        date_ymd: prompt::format_date_ymd(cx.now().wall),
        configured_model: model::model_arg(cfg.model.as_ref(), cfg.thinking.as_ref()),
        applied_model: cfg.model_applied.clone(),
    };
    cx.begin(on::work(work), AfterPrepare { session, unit })?;
    cx.model[Atlas].starting.insert((), unit);
    Ok(StartResult::Wait(Box::new(on::end_of(&START_END_KEY, START_WAIT))))
}

fn finish_start(cx: &mut Cx<'_>, unit: UnitNo, result: Result<SessionReply, Refusal>) {
    if cx.model[Atlas].starting.get(&()) == Some(&unit) {
        cx.model[Atlas].starting.remove(&());
        cx.end_of(&START_END_KEY, &result);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct AfterPrepare {
    session: SessionId,
    unit: UnitNo,
}

impl Step for AfterPrepare {
    type Came = PreparedAtlas;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<PreparedAtlas, Refusal>) -> Outcome<Done> {
        if cx.model[Atlas].starting.get(&()) != Some(&self.unit) {
            return Ok(Done {}.into());
        }
        let prepared = came?;
        if !cx.is_awaited::<SessionReply>(&START_END_KEY) {
            return Err(GivenUp::Refused.into());
        }
        let cfg = config(cx.model);
        let named = |id: &str| ConversationId::named(id).map_err(|_| Refusal::new(ErrorCode::BadArguments, "Invalid Atlas conversation name."));
        let (talk, source, fork_id) = match prepared.fork_decision {
            ForkDecision::New => (Talk::New, None, None),
            ForkDecision::Resume { id, path, .. } | ForkDecision::ResumeExistingCopy { target_id: id, path } | ForkDecision::RevertToOld { old_id: id, old_path: path } => {
                (Talk::GoesOn { conversation: named(&id)?, began: None, or_new: false }, Some(path), None)
            }
            ForkDecision::Fork { old_id, old_path, target_id } => (Talk::CopyOf(named(&old_id)?), Some(old_path), Some(named(&target_id)?)),
        };
        let atlas = harness::AtlasLaunch { session_dir: cx.model.engine.data().inside("home").expect("short name"), source, fork_id, extra_args: prepared.extra_args };

        let existing_tab = cfg.main_tab.filter(|tab| cx.model[Sessions].tab(*tab).is_ok());
        let (tab, agent, is_new_tab) = match (existing_tab, cfg.main_agent) {
            (Some(tab), Some(agent)) => (tab, agent, false),
            _ => (cx.new_id(), cx.new_id(), true),
        };

        let pane = existing_tab.and_then(|t| cx.model[Sessions].layout(self.session).ok()?.pane_of(t));
        let size_with = terminal::size_for(cx.model, cx.link(), None, pane, None);
        let harness_id = target_harness(cx.model);

        let chosen = Chosen { model: prepared.model_flag.as_deref().map(Line::cleaned), ..Chosen::default() };

        let wish = Wish {
            agent,
            owner: Owner::Tab(tab),
            session: Some(self.session),
            harness: harness_id,
            by: StartedBy::User { role: AgentRole::Atlas, asked: None },
            by_hand: true,
            gives_flags: false,
            unwatched: false,
            use_default_for_now: false,
            // The conversation is discovered asynchronously. No conflict was confirmed;
            // the harness must refuse any that would require a question.
            warned: vec![],
            project: None,
            folder: prepared.cwd,
            placement: Placement::Host,
            title: Some(Title { text: Words::new(cfg.name.as_str()), by_user: true }),
            talk,
            atlas: Some(Box::new(atlas)),
            anew: false,
            chosen,
            picked: None,
            prompt: None,
            tools: vec![],
            size: Some(size_with.size),
        };
        let looks = harness::looks(cx, &wish)?;
        cx.begin(
            on::work(looks),
            AfterLooks {
                session: self.session,
                unit: self.unit,
                tab,
                agent,
                is_new_tab,
                wish: Box::new(wish),
                size_with,
                files_dir: prepared.files_dir,
                warning: prepared.prepared.warning,
                session_model: prepared.session_model,
            },
        )?;
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        finish_start(cx, self.unit, Err(said.clone()));
    }
}
impl Unasked for AfterPrepare {
    fn is_for(&self) -> Option<on::EndOf> {
        Some(on::EndOf::of::<SessionReply>(&START_END_KEY))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct AfterLooks {
    session: SessionId,
    unit: UnitNo,
    tab: TabId,
    agent: AgentId,
    is_new_tab: bool,
    wish: Box<Wish>,
    size_with: terminal::StartsWith,
    files_dir: Place,
    warning: Option<Line>,
    session_model: Option<(Line, Option<Line>)>,
}

impl Step for AfterLooks {
    type Came = Saw;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Saw, Refusal>) -> Outcome<Done> {
        if cx.model[Atlas].starting.get(&()) != Some(&self.unit) {
            return Ok(Done {}.into());
        }
        let wish = self.wish.clone();
        self.prepare(cx, &wish, came?)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        finish_start(cx, self.unit, Err(said.clone()));
    }
}
impl LaunchAgent for AfterLooks {
    fn launch(self, cx: &mut Cx<'_>, launch: AgentLaunch) -> Outcome<Done> {
        if cx.model[Atlas].starting.get(&()) != Some(&self.unit) || !cx.is_awaited::<SessionReply>(&START_END_KEY) {
            return Err(GivenUp::Refused.into());
        }
        let begun = launch.start(cx, &self.wish, false)?.expect("not a restart");
        // Publish the session and binding only with a successful launch. Any refusal
        // rolls back this entire unit; given_up ends the wait in its own unit.
        let mut cfg = config(cx.model);
        let atlas = self.wish.atlas.as_ref().expect("Atlas start");
        cfg.pending_fork_from = atlas.fork_id.as_ref().and(atlas.source.clone());
        cfg.conversation = match &self.wish.talk {
            Talk::New => None,
            Talk::GoesOn { conversation, .. } => Some(conversation.clone()),
            Talk::CopyOf(_) => atlas.fork_id.clone(),
        };
        let open_in = OpenIn { folder: self.files_dir, project: None, alone: true };
        if cx.model[Sessions].session(self.session)?.works_in() != Some(&open_in) {
            sessions::works_in(cx, self.session, open_in);
        }
        cx.model[Atlas].notes_problem.remove(&());
        if let Some(warning) = self.warning {
            cx.model[Atlas].notes_problem.insert((), warning);
        }
        cx.model[Atlas].session_model.remove(&());
        if let Some(model) = self.session_model {
            cx.model[Atlas].session_model.insert((), model);
        }
        if self.is_new_tab {
            let row = Tab { session: self.session, title: Words::new(cfg.name.as_str()), child: Some(begun.child.get()), kind: Kind::Agent, stays: true, agent: Some(Its::of(self.agent)) };
            sessions::change(cx, self.session, Change::New { tab: self.tab, row, to: To::Side(Side::Main), front: Front::Keys, preview: false })?;
            terminal::starts_with(cx, begun.child, Some(self.size_with));
            terminal::shows(cx, self.tab, Some(begun.child), false);
        } else {
            sessions::atlas_tab_began(cx, self.tab, begun.child, Some(self.size_with));
        }

        cfg.main_tab = Some(self.tab);
        cfg.main_agent = Some(self.agent);
        cx.model[Atlas].config.insert((), cfg);

        let name = atlas_name(cx.model);
        input::drop_for_launch(cx, &format!("{name}'s pi started over"));
        let next_gen = cx.model[Atlas].launch_gen.get(&()).copied().unwrap_or(0) + 1;
        let now = cx.now().mono;
        cx.model[Atlas].launch_gen.insert((), next_gen);
        cx.model[Atlas].active_child.insert((), begun.child);
        cx.model[Atlas].launch_started.insert((), now);
        cx.model[Atlas].status_seen.remove(&());

        finish_start(cx, self.unit, Ok(SessionReply { session: self.session, tab: Some(self.tab) }));
        Ok(Done {}.into())
    }
}
impl Unasked for AfterLooks {
    fn is_for(&self) -> Option<on::EndOf> {
        Some(on::EndOf::of::<SessionReply>(&START_END_KEY))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct WaitStart;
impl Step for WaitStart {
    type Came = SessionReply;
    type Reply = SessionReply;
    fn go_on(self, _: &mut Cx<'_>, came: Result<SessionReply, Refusal>) -> Outcome<SessionReply> {
        Ok(came?.into())
    }
}

// ---- Command handlers

impl Handle<Atlas> for AtlasShow {
    /// An agent may bring Atlas before the user. Atlas itself doesn't, and only the user takes it away again.
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let is_itself = matches!(cx.caller, Caller::Agent { role: AgentRole::Atlas, .. });
        Ok(Target::new(Reach::AllLocal, Is::Setting { guarded: !self.open || is_itself, window: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if self.open && sessions::atlas_session(cx.model).is_none() {
            sessions::begin(cx, true);
        }
        sessions::shows_atlas(cx, self.open)?;
        Ok(Done {}.into())
    }
}

impl Handle<Atlas> for AtlasStart {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<SessionReply> {
        match start_atlas(cx)? {
            StartResult::Ready(reply) => Ok(reply.into()),
            StartResult::Wait(on_start) => cx.wait(*on_start, WaitStart),
        }
    }
}

impl Handle<Atlas> for AtlasSetModel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (model, thinking) = model::validate_model(self.model.as_ref(), self.thinking.as_ref())?;
        let mut cfg = config(cx.model);
        if cfg.model != model || cfg.thinking != thinking {
            if model.is_none() {
                cfg.model_applied = None;
            }
            cfg.model = model;
            cfg.thinking = thinking;
            cx.model[Atlas].config.insert((), cfg);
            cx.lasts();
        }
        Ok(Done {}.into())
    }
}

impl Handle<Atlas> for AtlasSetName {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let name = model::validate_name(self.name.as_str())?;
        let mut cfg = config(cx.model);
        if cfg.name != name {
            cfg.name = name.clone();
            let main_tab = cfg.main_tab;
            cx.model[Atlas].config.insert((), cfg);
            if let Some(tab) = main_tab {
                sessions::rename_tab(cx, tab, Words::new(name.as_str()));
            }
            cx.lasts();
        }
        Ok(Done {}.into())
    }
}

// ---- View projection

pub fn atlas(see: &See<'_>) -> Option<AtlasView> {
    let cfg = config(see.model);
    let open = sessions::desk(see).is_some_and(|d| d.atlas_open);
    let session = sessions::atlas_session(see.model).filter(|s| sessions::may_see_session(see, *s));

    // `Atlas` view is marked `shown` in `tables.rs`: gate `agent` and `tab` with `activity::is_shown`.
    let agent = cfg.main_agent.filter(|a| activity::is_shown(see, *a));
    let tab = cfg.main_tab.filter(|_| agent.is_some());

    let mark = tab.and_then(|t| sessions::tabs(see).0.get(&t).map(|row| row.mark)).unwrap_or(Mark::Quiet);

    let unread = see.model[Atlas].unread.get(&()).copied().unwrap_or(0);

    let live_model = agent.and_then(|a| activity::runs_on(see.model, a));
    let session_model = see.model[Atlas].session_model.get(&());
    let model = live_model.or_else(|| session_model.map(|(m, _)| m.clone())).or_else(|| cfg.model.clone());
    let thinking = session_model.and_then(|(_, t)| t.clone()).or_else(|| cfg.thinking.clone());

    let last_change = ledger::last_change(see.model, see.who);
    let notes_problem = see.model[Atlas].notes_problem.get(&()).cloned();

    Some(AtlasView {
        name: cfg.name,
        open,
        mark,
        unread: unread.into(),
        proposals: vec![],
        memory_indexing: memory::is_indexing(see.model),
        agent,
        session,
        tab,
        model,
        thinking,
        last_change,
        notes_problem,
        proposals_problem: None,
    })
}

#[cfg(test)]
pub(crate) fn use_harness(cx: &mut Cx<'_>, harness: HarnessId) {
    cx.model[Atlas].harness_override.insert((), harness);
}
