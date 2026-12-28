//! `deckhand_core::sessions` in the simulator: shells, pane splits, moves, focus, zoom, typing,
//! copy selection, close confirmations, core crashes/restarts, and holder restarts.

use std::{collections::BTreeSet, time::Duration};

use deckhand_core::{
    engine::testing::{What as Left, may},
    launch,
    model::place::Place,
    sessions::{self, Sessions as SessionsDomain},
    terminal::Terminals,
    views::See,
    workspace::OpenIn,
};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    caller::Caller,
    command::desk::{Direction, NewShell, PaneContent, PaneSplit, PaneZoom, SessionClose, SessionFocus, ShellOpen, StartSize, TabClose, TabFocus, TerminalCopySelection, TerminalSendText},
    error::ErrorCode,
    id::{SessionId, TabId},
    message::{CallWhat, CopySelection, Final},
    policy::{Level, Reach},
    text::Text,
    view::{ShellState, TabShows},
};

use crate::{
    lane::{Dice, Did, Does, Lane, Step},
    run::{AGENT, BROWSER, Run, WINDOW},
};

const WHY: &str = "sessions invariants check layouts, membership, focus, views, and holder cleanup directly";
const WORK_DIR: &str = "/w/sim-sessions";

/// Common expected refusals when concurrent steps, kills, disconnects, or protection guards collide.
const RACE_REFUSALS: &[ErrorCode] = &[
    ErrorCode::NotFound,
    ErrorCode::NotNow,
    ErrorCode::WrongKind,
    ErrorCode::Busy,
    ErrorCode::QueueFull,
    ErrorCode::Gone,
    ErrorCode::UserOnly,
    ErrorCode::NotPermitted,
    ErrorCode::OutOfReach,
    ErrorCode::Declined,
    ErrorCode::Cancelled,
    ErrorCode::Interrupted,
    ErrorCode::Timeout,
    ErrorCode::NoWindow,
    ErrorCode::GivenLess,
    ErrorCode::Stale,
];

struct ShellOpenAttempt {
    req: usize,
    tab: TabId,
    child: ChildKey,
}

struct SendTextAttempt {
    req: usize,
    child: ChildKey,
    bytes: Vec<u8>,
    verified: bool,
}

#[derive(Default)]
pub struct Sessions {
    /// Atlas session id, once created for protection checks.
    atlas: Option<SessionId>,
    /// Requests we issued that opened a shell or split a pane with a shell.
    shell_opens: Vec<ShellOpenAttempt>,
    pane_splits: Vec<usize>,
    send_texts: Vec<SendTextAttempt>,
    tab_closes: Vec<usize>,
    session_closes: Vec<usize>,
}

impl Lane for Sessions {
    const STEPS: &[Step<Self>] = &[
        ("ensure_session", 5, Self::ensure_session),
        ("open_shell", 14, Self::open_shell),
        ("split_shell", 14, Self::split_shell),
        ("split_move", 5, Self::split_move),
        ("focus_tab", 5, Self::focus_tab),
        ("focus_session", 4, Self::focus_session),
        ("zoom_pane", 4, Self::zoom_pane),
        ("prompt_mark", 12, Self::prompt_mark),
        ("send_text", 14, Self::send_text),
        ("copy_selection", 3, Self::copy_selection),
        ("close_tab", 5, Self::close_tab),
        ("close_session", 4, Self::close_session),
    ];
    const SOMETIMES: &[&str] = &["a shell ran", "a shell start failed and cleaned up", "a pane split opened a shell", "a shell received text", "a tab closed", "a session closed"];
    const WITH: &'static [&'static str] = &["children"];

    fn always(&mut self, run: &mut Run) {
        if run.desk.there.0.borrow().is_dead {
            return;
        }
        let model = run.desk.model();
        let see = See { model, who: &Caller::UserHere {}, client: None };

        // 1. Every session's rendered PaneLayout must satisfy protocol wire invariants.
        let panes_table = sessions::panes(&see);
        let tabs_table = sessions::tabs(&see);
        let sessions_table = sessions::sessions(&see).expect("sessions view");

        for (sid, panes) in &panes_table.0 {
            assert_eq!(panes.check(), Ok(()), "invalid pane layout for {sid}: {panes:?}");
            assert!(sessions_table.0.contains_key(sid), "panes exist for missing session {sid}");
        }

        let mut shell_ran = false;
        // 2. Every visible tab must belong to an existing session and appear in its layout.
        for (tid, tab) in &tabs_table.0 {
            assert!(sessions_table.0.contains_key(&tab.session), "tab {tid} points to missing session {}", tab.session);
            let layout = model[SessionsDomain].layout(tab.session).expect("session layout");
            assert!(layout.pane_of(*tid).is_some(), "tab {tid} missing from layout of {}", tab.session);
            if matches!(&tab.shows, TabShows::Shell(s) if matches!(s.state, ShellState::AtPrompt | ShellState::Running | ShellState::Unknown)) {
                shell_ran = true;
            }
        }

        // 3. Atlas session, once created, can never be closed.
        if let Some(atlas) = self.atlas
            && run.lost == 0
        {
            assert!(sessions_table.0.contains_key(&atlas), "Atlas session {atlas} was closed!");
        }
        if shell_ran {
            run.reached("a shell ran");
        }
        self.record_reached(run);
    }

    fn heals(&mut self, run: &mut Run) {
        // Settle any pending 3s shell startup clocks and drain holder Front/InputIfIdle replies.
        run.later(Duration::from_secs(4));
        run.desk.holder(|h| h.reads_all());
    }

    fn at_rest(&mut self, run: &mut Run) {
        self.record_reached(run);
        let model = run.desk.model();
        let see = See { model, who: &Caller::UserHere {}, client: None };
        let tabs_table = sessions::tabs(&see);
        let sessions_table = sessions::sessions(&see).expect("sessions view");
        let panes_table = sessions::panes(&see);

        // Every session in views has a valid pane layout and all its tabs exist.
        for (sid, row) in &sessions_table.0 {
            let panes = panes_table.0.get(sid).expect("every session has panes");
            assert_eq!(panes.check(), Ok(()));
            let visible: BTreeSet<TabId> = row.tabs.iter().copied().collect();
            for tid in &visible {
                assert_eq!(tabs_table.0.get(tid).map(|t| t.session), Some(*sid));
            }
        }
        // No shell tab is stuck in Starting or NotStarted once the system has healed and settled.
        for (tid, tab) in &tabs_table.0 {
            if let TabShows::Shell(shell) = &tab.shows {
                assert_ne!(shell.state, ShellState::Starting, "shell tab {tid} stuck in Starting at rest");
                assert_ne!(shell.state, ShellState::NotStarted, "shell tab {tid} orphaned in NotStarted at rest");
            }
        }
    }
}

impl Sessions {
    fn record_reached(&mut self, run: &mut Run) {
        let tabs_table = {
            let model = run.desk.model();
            let see = See { model, who: &Caller::UserHere {}, client: None };
            sessions::tabs(&see)
        };
        self.shell_opens.retain(|attempt| {
            // Count only the turn in which this provisional tab disappears. A failed holder child
            // is over without ever having run; a refusal by the gate has no such child.
            if tabs_table.0.contains_key(&attempt.tab) {
                return true;
            }
            let failed = {
                let h = &run.desk.there.0.borrow().holder;
                h.over().contains(&attempt.child) && !h.ran.iter().any(|it| it.key == attempt.child)
            };
            let asked = &run.judge.book[attempt.req];
            if failed && asked.is_heard && asked.refused().is_some() {
                run.reached("a shell start failed and cleaned up");
            }
            false
        });
        for &n in &self.pane_splits {
            if matches!(run.judge.book[n].end, Some(Final::Ok(_))) {
                run.reached("a pane split opened a shell");
            }
        }
        for attempt in &mut self.send_texts {
            if matches!(run.judge.book[attempt.req].end, Some(Final::Ok(_))) {
                let delivered = {
                    let h = &run.desk.there.0.borrow().holder;
                    if !h.running().contains(&attempt.child) && !h.over().contains(&attempt.child) {
                        continue;
                    }
                    let copies = h.got(attempt.child).0.windows(attempt.bytes.len()).filter(|chunk| *chunk == attempt.bytes).count();
                    assert!(copies <= 1, "duplicate send {} to {:?}", attempt.req, attempt.child);
                    copies == 1
                };
                if delivered && !attempt.verified {
                    attempt.verified = true;
                    run.reached("a shell received text");
                }
            }
        }
        for &n in &self.tab_closes {
            if matches!(run.judge.book[n].end, Some(Final::Ok(_))) {
                run.reached("a tab closed");
            }
        }
        for &n in &self.session_closes {
            if matches!(run.judge.book[n].end, Some(Final::Ok(_))) {
                run.reached("a session closed");
            }
        }
    }

    fn setup(run: &mut Run) {
        run.desk.there.0.borrow().files.folder(WORK_DIR);
        run.does(|cx| {
            launch::users_environment(cx, [("HOME".into(), "/home/ada".into()), ("PATH".into(), "/usr/bin:/bin".into()), ("SHELL".into(), "/bin/sh".into())].into());
            may(cx, AGENT as u64, Level::Free, Some(Reach::AllLocal));
        });
    }

    fn non_atlas_sessions(&self, run: &Run) -> Vec<SessionId> {
        let model = run.desk.model();
        let see = See { model, who: &Caller::UserHere {}, client: None };
        sessions::sessions(&see).map(|t| t.0.into_keys().filter(|sid| model[SessionsDomain].session(*sid).is_ok_and(|s| !s.is_atlas())).collect()).unwrap_or_default()
    }

    fn shell_tabs(&self, run: &Run) -> Vec<(TabId, SessionId)> {
        let model = run.desk.model();
        let see = See { model, who: &Caller::UserHere {}, client: None };
        sessions::tabs(&see).0.into_iter().filter(|(_, row)| matches!(row.shows, TabShows::Shell(_))).map(|(tid, row)| (tid, row.session)).collect()
    }

    fn live_shell_children(&self, run: &Run) -> Vec<ChildKey> {
        let model = run.desk.model();
        let terminals = &model[Terminals];
        run.desk.there.0.borrow().holder.running().into_iter().filter(|child| terminals.is_live(*child)).collect()
    }

    fn user_caller(run: &Run, dice: &mut Dice) -> Option<usize> {
        dice.one_of([WINDOW, WINDOW, BROWSER].into_iter().filter(|&who| run.is_here(who)))
    }

    fn ensure_session(&mut self, run: &mut Run, _dice: &mut Dice) -> Did {
        Self::setup(run);
        if self.atlas.is_none() {
            let mut atlas = None;
            run.does(|cx| {
                atlas = Some(sessions::begin(cx, true));
            });
            if let Some(id) = atlas
                && run.desk.model()[SessionsDomain].session(id).is_ok()
            {
                self.atlas = Some(id);
            }
        }
        if self.non_atlas_sessions(run).len() >= 3 {
            return None;
        }
        run.does(|cx| {
            let s = sessions::begin(cx, false);
            sessions::works_in(cx, s, OpenIn { folder: Place::new(WORK_DIR).expect("work"), project: None, alone: true });
        });
        Some(())
    }

    fn open_shell(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        Self::setup(run);
        let who = Self::user_caller(run, dice)?;
        let sessions = self.non_atlas_sessions(run);
        let session = if sessions.is_empty() {
            let mut made = None;
            run.does(|cx| {
                let s = sessions::begin(cx, false);
                sessions::works_in(cx, s, OpenIn { folder: Place::new(WORK_DIR).expect("work"), project: None, alone: true });
                made = Some(s);
            });
            made?
        } else {
            dice.one_of(sessions)?
        };
        let before_tabs: BTreeSet<TabId> = self.shell_tabs(run).into_iter().filter(|(_, s)| *s == session).map(|(t, _)| t).collect();
        let size = if dice.below(3) == 0 { Some(StartSize::NotLaidOut) } else { None };
        let n = run.next_request();
        let asked = run.asks(who, ShellOpen { session, folder: None, pane: None, size }, vec![Does::runs("/bin/sh").perhaps()]);
        asked.in_own_words(RACE_REFUSALS.iter().copied());
        if let Some((tab, _)) = self.shell_tabs(run).into_iter().find(|(t, s)| *s == session && !before_tabs.contains(t))
            && let Some(child) = run.desk.model()[SessionsDomain].tab(tab).ok().and_then(|row| row.child).and_then(ChildKey::new)
        {
            self.shell_opens.push(ShellOpenAttempt { req: n, tab, child });
            // Other children compete for the general failure step. Also exercise failure of this
            // particular spawn before any other command can close its provisional tab.
            if dice.below(4) == 0 && run.desk.there.0.borrow().holder.linked {
                run.desk.holder(|h| h.reads_all());
                if run.desk.there.0.borrow().holder.starting().contains(&child) {
                    run.holder_says(|h| h.fails(child, deckhand_holder_wire::record::Step::Program, 2));
                }
            }
        }
        Some(())
    }

    fn split_shell(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        Self::setup(run);
        let who = Self::user_caller(run, dice)?;
        let candidates: Vec<_> = self
            .non_atlas_sessions(run)
            .into_iter()
            .flat_map(|session| {
                let layout = run.desk.model()[SessionsDomain].layout(session).ok()?;
                let non_empty: Vec<_> = layout.panes_of(sessions::Side::Main).filter(|&p| layout.strip(p).next().is_some()).collect();
                Some(non_empty)
            })
            .flatten()
            .collect();
        let pane = dice.one_of(candidates)?;
        let direction = dice.one_of([Direction::Left, Direction::Right, Direction::Up, Direction::Down])?;
        let n = run.next_request();
        let asked = run.asks(who, PaneSplit { direction, content: PaneContent::Shell(NewShell { size: None }), pane: Some(pane), focus: Some(true) }, vec![Does::runs("/bin/sh").perhaps()]);
        asked.in_own_words(RACE_REFUSALS.iter().copied());
        self.pane_splits.push(n);
        Some(())
    }

    fn split_move(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = Self::user_caller(run, dice)?;
        let (tab, session) = dice.one_of(self.shell_tabs(run))?;
        let panes: Vec<_> = run.desk.model()[SessionsDomain].layout(session).ok()?.panes_of(sessions::Side::Main).collect();
        let pane = dice.one_of(panes)?;
        let direction = dice.one_of([Direction::Right, Direction::Down])?;
        let asked = run.asks(who, PaneSplit { direction, content: PaneContent::Move(tab), pane: Some(pane), focus: None }, Does::nothing(WHY));
        asked.in_own_words(RACE_REFUSALS.iter().copied());
        Some(())
    }

    fn focus_tab(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = Self::user_caller(run, dice)?;
        let (tab, _) = dice.one_of(self.shell_tabs(run))?;
        let asked = run.asks(who, TabFocus { tab }, Does::nothing(WHY));
        asked.in_own_words(RACE_REFUSALS.iter().copied());
        Some(())
    }

    fn focus_session(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = Self::user_caller(run, dice)?;
        let session = dice.one_of(self.non_atlas_sessions(run))?;
        let asked = run.asks(who, SessionFocus { session }, Does::nothing(WHY));
        asked.in_own_words(RACE_REFUSALS.iter().copied());
        Some(())
    }

    fn zoom_pane(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = Self::user_caller(run, dice)?;
        let session = dice.one_of(self.non_atlas_sessions(run))?;
        let panes: Vec<_> = run.desk.model()[SessionsDomain].layout(session).ok()?.panes_of(sessions::Side::Main).collect();
        let pane = dice.one_of(panes)?;
        let zoom = dice.one_of([None, Some(true), Some(false)])?;
        let asked = run.asks(who, PaneZoom { pane: Some(pane), zoom }, Does::nothing(WHY));
        asked.in_own_words(RACE_REFUSALS.iter().copied());
        Some(())
    }

    fn prompt_mark(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let child = dice.one_of(self.live_shell_children(run))?;
        let bytes: &[u8] = if dice.below(3) != 0 { b"\x1b]133;A\x07$ " } else { b"\x1b]133;C\x07" };
        run.desk.holder(|h| {
            let mut out = h.reads_all();
            out.extend(h.reads_input(child, 1024));
            h.prints(child, bytes);
            out.extend(h.sends(child));
            out
        });
        Some(())
    }

    fn send_text(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let running_tabs: Vec<_> = {
            let model = run.desk.model();
            let running = run.desk.there.0.borrow().holder.running();
            self.shell_tabs(run).into_iter().filter(|(tid, _)| model[SessionsDomain].tab(*tid).ok().and_then(|row| row.child).and_then(ChildKey::new).is_some_and(|c| running.contains(&c))).collect()
        };
        let (tab, _) = dice.one_of(if running_tabs.is_empty() { self.shell_tabs(run) } else { running_tabs })?;
        let who = dice.one_of([WINDOW, WINDOW, AGENT].into_iter().filter(|&w| run.is_here(w)))?;
        let tracked = run.desk.model()[SessionsDomain].tab(tab).ok().and_then(|row| row.child).and_then(ChildKey::new).and_then(|child| {
            let h = &run.desk.there.0.borrow().holder;
            h.running().contains(&child).then_some(child)
        });
        let n = run.next_request();
        let text = format!("echo request-{n}");
        let asked = run.asks(who, TerminalSendText { tab, text: Text::new(&text).expect("text"), submit: Some(true), generated: None }, vec![Does::runs("input_if_idle").perhaps()]);
        asked.in_own_words(RACE_REFUSALS.iter().copied());
        if let Some(child) = tracked {
            self.send_texts.push(SendTextAttempt { req: n, child, bytes: format!("{text}\r").into_bytes(), verified: false });
        }
        Some(())
    }

    fn copy_selection(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = Self::user_caller(run, dice)?;
        let (tab, _) = dice.one_of(self.shell_tabs(run))?;
        let asked = run.asks(who, TerminalCopySelection { tab }, vec![Does::looks(Left::Call(CallWhat::CopySelection(CopySelection { tab }))).perhaps()]);
        asked.in_own_words(RACE_REFUSALS.iter().copied());
        Some(())
    }

    fn close_tab(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = Self::user_caller(run, dice)?;
        let (tab, _) = dice.one_of(self.shell_tabs(run))?;
        let n = run.next_request();
        let asked = run.asks(who, TabClose { tab, comments: None, unsaved: None }, Does::nothing(WHY));
        asked.in_own_words(RACE_REFUSALS.iter().copied());
        self.tab_closes.push(n);
        Some(())
    }

    fn close_session(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = Self::user_caller(run, dice)?;
        let mut choices = self.non_atlas_sessions(run);
        // Occasionally attempt closing Atlas too, proving Atlas can never be closed.
        if let Some(atlas) = self.atlas
            && dice.below(5) == 0
        {
            choices.push(atlas);
        }
        let session = dice.one_of(choices)?;
        let n = run.next_request();
        let asked = run.asks(who, SessionClose { session, comments: None, unsaved: None }, Does::nothing(WHY));
        asked.in_own_words(RACE_REFUSALS.iter().copied());
        self.session_closes.push(n);
        Some(())
    }
}
