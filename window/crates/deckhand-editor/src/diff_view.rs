//! A diff: a unified patch as the core gives it (changes_diff), in one column or side by side, over
//! gpui-component's Diff (syntax and intra-line emphasis on a worker, one virtual list). What is
//! ours: the hunks as things to go to and to act on.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use deckhand_kit::{ControlSize, IconButton};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffAnnotation, DiffEvent, DiffFile, DiffLinePosition, DiffMode, DiffParseOptions, DiffSide, DiffSpanHighlight, DiffState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, KeyContext, SharedString, Subscription, Window, actions, div};

use crate::find::{FindBar, FindEvent};
use crate::languages::language_of;

actions!(deckhand_diff, [NextHunk, PreviousHunk, KeepHunk, OpenHere]);

const CONTEXT: &str = "DeckhandDiff";
/// Unchanged lines kept around a change; the rest folds.
const CONTEXT_LINES: usize = 3;
/// The file of a patch that names none, when the caller does not either.
const NO_PATH: &str = "changes";

pub(crate) fn init(cx: &mut App) {
    let on = Some(CONTEXT);
    cx.bind_keys(["f7", "alt-f5"].map(|keys| KeyBinding::new(keys, NextHunk, on)));
    cx.bind_keys(["shift-f7", "alt-shift-f5"].map(|keys| KeyBinding::new(keys, PreviousHunk, on)));
    cx.bind_keys([KeyBinding::new("escape", KeepHunk, Some("DeckhandDiffAsks")), KeyBinding::new("o", OpenHere, Some("DeckhandDiffReads"))]);
}

/// One hunk of the patch.
#[derive(Clone, Debug, PartialEq)]
pub struct DiffHunk {
    pub path: SharedString,
    /// The patch's file it is in.
    pub file: usize,
    /// The whole "@@ -a,b +c,d @@ …" line: what changes_stage_hunk finds it by.
    pub header: String,
    /// A patch of this hunk alone, for `git apply` (`-R` to take it back).
    pub patch: String,
    /// Its first and last changed lines.
    pub first: DiffLinePosition,
    pub last: DiffLinePosition,
    /// All its lines are here: none was cut off at the core's limit.
    pub complete: bool,
    /// The line it starts at in the old file and in the new one.
    pub old_start: usize,
    pub new_start: usize,
}

impl DiffHunk {
    /// Its lines, without the header.
    pub fn body(&self) -> &str {
        let from = self.patch.find("\n@@ ").map_or(0, |at| at + 1);
        self.patch[from..].split_once('\n').map_or("", |(_, body)| body)
    }
}

/// "@@ -1,2 +3 @@": (1, 2, 3, 1).
fn hunk_header(line: &str) -> Option<(usize, usize, usize, usize)> {
    let mut sides = line.strip_prefix("@@ -")?.split(" @@").next()?.split(" +").map(|side| {
        let (start, count) = side.split_once(',').unwrap_or((side, "1"));
        Some((start.parse::<usize>().ok()?, count.parse::<usize>().ok()?))
    });
    let ((a, b), (c, d)) = (sides.next()??, sides.next()??);
    Some((a, b, c, d))
}

/// `file` in the language an editor has it in.
fn coloured(file: DiffFile) -> DiffFile {
    let language = language_of(file.path());
    file.with_language(language)
}

/// The lines of a diff as one text, to find something in.
#[derive(Default)]
struct DiffText {
    text: String,
    /// Where each line starts in it, and where it is in the diff.
    lines: Vec<(usize, DiffLinePosition)>,
}

impl DiffText {
    fn push(&mut self, at: DiffLinePosition, line: &str) {
        self.lines.push((self.text.len(), at));
        self.text.push_str(line);
        self.text.push('\n');
    }

    /// The parts of its lines that `range` covers.
    fn spans(&self, range: Range<usize>) -> impl Iterator<Item = (&DiffLinePosition, Range<usize>)> {
        let first = self.lines.partition_point(|(start, _)| *start <= range.start).saturating_sub(1);
        self.lines[first..]
            .iter()
            .enumerate()
            .take_while({
                let end = range.end;
                move |(_, (start, _))| *start < end
            })
            .map(move |(ix, (start, at))| {
                let end = self.lines.get(first + ix + 1).map_or(self.text.len(), |(next, _)| *next) - 1;
                (at, range.start.max(*start) - start..range.end.min(end) - start)
            })
    }
}

/// The hunks of `patch`, whose files are `files` (the same patch, parsed), and the lines they have.
fn hunks_of(patch: &str, files: &[DiffFile]) -> (Vec<DiffHunk>, DiffText) {
    let (mut out, mut whole) = (Vec::new(), DiffText::default());
    let mut lines = patch.split_inclusive('\n').peekable();
    let (mut file, mut head, mut named) = (None::<usize>, String::new(), false);
    while let Some(raw) = lines.next() {
        let line = raw.trim_end_matches(['\r', '\n']);
        // a file starts at its Git line, or at "---" in a patch without them
        if line.starts_with("diff --git ") || line.starts_with("--- ") && (named || file.is_none()) {
            file = Some(file.map_or(0, |f| f + 1));
            (head, named) = (String::new(), false);
        }
        let Some((old_start, old_count, new_start, new_count)) = hunk_header(line) else {
            named |= line.starts_with("+++ ");
            head.push_str(raw);
            continue;
        };
        let Some((ix, path)) = file.and_then(|ix| Some((ix, files.get(ix)?.path().clone()))) else { continue };
        let mut text = format!("{head}{raw}");
        let (mut old, mut new) = (0, 0);
        let mut changed: Option<(DiffLinePosition, DiffLinePosition)> = None;
        while let Some(body) = lines.next_if(|l| l.starts_with('\\') || (old < old_count || new < new_count) && !l.starts_with("diff --git ")) {
            text.push_str(body);
            let sign = body.as_bytes()[0];
            if sign == b'\\' {
                continue;
            }
            old += usize::from(sign != b'+');
            new += usize::from(sign != b'-');
            let at = match sign {
                b'-' => DiffLinePosition::new(path.clone(), DiffSide::Original, old_start + old - 1),
                _ => DiffLinePosition::new(path.clone(), DiffSide::Modified, new_start + new - 1),
            };
            let line = body.trim_end_matches(['\r', '\n']);
            whole.push(at.clone(), line.strip_prefix([' ', '+', '-']).unwrap_or(line));
            if !matches!(sign, b'+' | b'-') {
                continue;
            }
            changed = Some((changed.map_or_else(|| at.clone(), |c| c.0), at));
        }
        if let Some((first, last)) = changed {
            let complete = old >= old_count && new >= new_count;
            out.push(DiffHunk { path, file: ix, header: line.to_owned(), patch: text, first, last, complete, old_start, new_start });
        }
    }
    (out, whole)
}

/// `patch` with its file's header. The core's text of one file is its hunks alone, from the first
/// "@@ " (changes_diff_read); the parser, and a hunk's own patch, need the lines that name it.
fn with_header<'a>(path: Option<&str>, patch: &'a str) -> Cow<'a, str> {
    let Some(first) = patch.lines().next().filter(|l| hunk_header(l).is_some()) else { return patch.into() };
    let path = path.filter(|p| !p.is_empty()).unwrap_or(NO_PATH);
    let side = |prefix: &str| {
        // as Git writes a name that would not read back as it is
        if path.contains(|c: char| c.is_control() || matches!(c, '"' | '\\')) {
            let quoted: String = path.bytes().map(|b| if (b' '..0x7f).contains(&b) && !matches!(b, b'"' | b'\\') { char::from(b).to_string() } else { format!("\\{b:03o}") }).collect();
            format!("\"{prefix}/{quoted}\"")
        } else {
            // a tab ends a name with a space in it
            format!("{prefix}/{path}{}", if path.contains(' ') { "\t" } else { "" })
        }
    };
    // the core's own hunk of an untracked file; Git never writes a section for an empty side
    let old = if first.starts_with("@@ -0,0 ") && first.ends_with("@@ new file") { "/dev/null".into() } else { side("a") };
    format!("--- {old}\n+++ {}\n{patch}", side("b")).into()
}

type RunHunk = Rc<dyn Fn(&DiffHunk, &mut Window, &mut App)>;

/// A button on every hunk: Stage, Unstage, Revert …
#[derive(Clone)]
pub struct HunkAction {
    label: SharedString,
    /// what the button says that does it, when it asks first
    sure: Option<SharedString>,
    run: RunHunk,
}

impl HunkAction {
    pub fn new(label: impl Into<SharedString>, run: impl Fn(&DiffHunk, &mut Window, &mut App) + 'static) -> Self {
        Self { label: label.into(), sure: None, run: Rc::new(run) }
    }

    /// It asks first, in its place: `sure` is the button that says yes.
    pub fn asks(mut self, sure: impl Into<SharedString>) -> Self {
        self.sure = Some(sure.into());
        self
    }
}

/// The user wants the file at `path`, as the patch names it, at `line`.
pub struct OpenFile {
    pub path: String,
    pub line: usize,
}

impl EventEmitter<OpenFile> for DiffView {}

pub struct DiffView {
    opens: bool,
    /// Long lines are broken.
    wrap: bool,
    state: Entity<DiffState>,
    hunks: Rc<Vec<DiffHunk>>,
    actions: Rc<Vec<HunkAction>>,
    /// The hunk and the action of it that is being asked about.
    asked: Option<(usize, usize)>,
    /// The hunks that something is being done with.
    working: Vec<DiffHunk>,
    /// The file the patch is of, when it was given.
    path: Option<String>,
    /// The hunk last gone to; none after a scroll by hand.
    current: Option<usize>,
    error: Option<SharedString>,
    /// In the place of a diff: of which file, and why there is none.
    message: Option<(SharedString, SharedString)>,
    text: Rc<DiffText>,
    finding: Option<(Entity<FindBar>, Subscription)>,
    focus: FocusHandle,
    _scrolled: Subscription,
}

impl DiffView {
    pub fn new(patch: &str, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| DiffState::new([], cx).with_context_lines(Some(CONTEXT_LINES)));
        let scrolled = cx.subscribe(&state, |this, _, event, _| {
            if let DiffEvent::Scrolled = event {
                this.current = None;
            }
        });
        let mut this = Self {
            opens: false,
            wrap: false,
            state,
            hunks: Rc::default(),
            actions: Rc::default(),
            asked: None,
            working: Vec::new(),
            path: None,
            current: None,
            error: None,
            message: None,
            text: Rc::default(),
            finding: None,
            focus: cx.focus_handle(),
            _scrolled: scrolled,
        };
        this.set_patch(patch, cx);
        this
    }

    /// Another patch, or the same one read again. One cut short at the core's limit is shown as far
    /// as it goes; one that is no diff says so.
    pub fn set_patch(&mut self, patch: &str, cx: &mut Context<Self>) {
        self.show(None, patch, cx);
    }

    /// The core's diff of the file at `path`: its hunks, with no lines that name it.
    pub fn set_patch_for_path(&mut self, path: &str, patch: &str, cx: &mut Context<Self>) {
        self.show(Some(path), patch, cx);
    }

    /// Says why there is no diff of the file at `path` ("": of none), in its place.
    pub fn set_message(&mut self, path: &str, text: &str, cx: &mut Context<Self>) {
        self.show(None, "", cx);
        self.message = Some((path.to_owned().into(), text.to_owned().into()));
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|(_, text)| text.as_ref())
    }

    fn show(&mut self, path: Option<&str>, patch: &str, cx: &mut Context<Self>) {
        self.message = None;
        let patch = &*with_header(path, patch);
        let (files, error) = match DiffFile::parse_with(patch, DiffParseOptions::new().truncated_hunks(true)) {
            Ok(files) => (files.into_iter().map(coloured).collect::<Vec<_>>(), None),
            Err(why) => (Vec::new(), Some(format!("This diff cannot be shown: {why}").into())),
        };
        let seen = path.filter(|path| self.path.as_deref() == Some(*path)).and_then(|_| self.scrolled_to(cx));
        self.path = path.map(str::to_owned);
        self.error = error;
        let (hunks, text) = hunks_of(patch, &files);
        (self.hunks, self.text) = (Rc::new(hunks), Rc::new(text));
        (self.current, self.asked) = (None, None);
        self.state.update(cx, |s, cx| s.set_files(files, cx));
        if let Some(seen) = seen {
            self.scroll_near(seen, cx);
        }
        self.look(false, cx);
        cx.notify();
    }

    // ---- find ----

    /// Opens find over the diff, or goes back to it.
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.state.read(cx).selected_text(cx);
        let (bar, _) = self.finding.get_or_insert_with(|| {
            let bar = cx.new(|cx| FindBar::new(window, cx));
            let events = cx.subscribe_in(&bar, window, Self::on_find);
            (bar, events)
        });
        bar.update(cx, |bar, cx| bar.show(&selected, window, cx));
        cx.notify();
    }

    pub fn finding(&self) -> Option<&Entity<FindBar>> {
        self.finding.as_ref().map(|(bar, _)| bar)
    }

    pub fn find_step(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.finding().cloned() {
            Some(bar) => bar.update(cx, |bar, cx| bar.step_on(back, cx)),
            None => self.find(window, cx),
        }
    }

    fn look(&mut self, goes: bool, cx: &mut Context<Self>) {
        let Some((bar, _)) = &self.finding else { return };
        let text = self.text.text.clone();
        bar.update(cx, |bar, cx| {
            let near = bar.current_match().map_or(0, |m| m.start);
            bar.look(move || text, Vec::new(), near, goes, cx);
        });
    }

    fn on_find(&mut self, bar: &Entity<FindBar>, event: &FindEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FindEvent::Asked => self.look(true, cx),
            FindEvent::Found { goes } => {
                let current = bar.read(cx).current_match().filter(|_| *goes);
                if let Some(at) = current.and_then(|m| self.text.spans(m).next().map(|(at, _)| at.clone())) {
                    self.state.update(cx, |s, cx| s.scroll_to_line(at, cx));
                }
                cx.notify();
            }
            FindEvent::Step { back } => self.find_step(*back, window, cx),
            FindEvent::Replace { .. } | FindEvent::Within(_) => {}
            FindEvent::Closed => {
                self.finding = None;
                window.focus(&self.focus, cx);
                cx.notify();
            }
        }
    }

    /// The line at the top of what is seen; none at the start of the diff.
    fn scrolled_to(&self, cx: &App) -> Option<DiffLinePosition> {
        let top = self.state.read(cx).top_visible_line(DiffSide::Modified)?;
        (top.line() > self.hunks.first()?.new_start).then_some(top)
    }

    /// To that line, or what is left of the diff around it.
    fn scroll_near(&mut self, seen: DiffLinePosition, cx: &mut Context<Self>) {
        let near = || Some(self.hunks.iter().find(|h| h.new_start >= seen.line()).or(self.hunks.last())?.first.clone());
        let to = if self.state.read(cx).has_line(&seen) { Some(seen) } else { near() };
        if let Some(to) = to {
            self.state.update(cx, |s, cx| s.scroll_to_line(to, cx));
        }
    }

    /// The component's state: files, folds, selected lines, scroll.
    pub fn state(&self) -> &Entity<DiffState> {
        &self.state
    }

    pub fn hunks(&self) -> &[DiffHunk] {
        &self.hunks
    }

    pub fn current_hunk(&self) -> Option<&DiffHunk> {
        self.hunks.get(self.current?)
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn set_hunk_actions(&mut self, actions: Vec<HunkAction>, cx: &mut Context<Self>) {
        (self.actions, self.asked) = (Rc::new(actions), None);
        cx.notify();
    }

    /// The hunks whose buttons wait: something is being done with them.
    pub fn set_working(&mut self, hunks: Vec<DiffHunk>, cx: &mut Context<Self>) {
        self.working = hunks;
        cx.notify();
    }

    fn is_working(&self, hunk: &DiffHunk) -> bool {
        // (what is staged moves the others along: on one side their lines keep their numbers)
        self.working.iter().any(|w| w.path == hunk.path && (w.new_start == hunk.new_start || w.old_start == hunk.old_start) && w.body() == hunk.body())
    }

    /// Whether there is a hunk with an action `n`.
    pub fn can_act(&self, n: usize) -> bool {
        n < self.actions.len() && !self.hunks.is_empty()
    }

    /// Does the action `n` of the hunk last gone to, or else of the first in view; one that asks first
    /// is done the second time.
    pub fn act(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.current.is_none() && self.can_act(n) {
            self.step(true, cx);
        }
        if let Some(ix) = self.current {
            self.press(ix, n, window, cx);
        }
    }

    fn press(&mut self, ix: usize, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(hunk), Some(action)) = (self.hunks.get(ix).cloned(), self.actions.get(n).cloned()) else { return };
        if !hunk.complete || self.is_working(&hunk) {
            return;
        }
        let asks = action.sure.is_some() && self.asked != Some((ix, n));
        self.asked = asks.then_some((ix, n));
        cx.notify();
        if !asks {
            // (not in the middle of this view's own update)
            window.defer(cx, move |window, cx| (action.run)(&hunk, window, cx));
        }
    }

    /// The buttons under a hunk, or the question one of them asks.
    fn hunk_buttons(&self, ix: usize, view: &Entity<Self>) -> Div {
        // (no height of its own: the component's padding around it is as high as the buttons)
        let row = h_flex().w_full().h_0().gap_1().justify_end();
        let Some(hunk) = self.hunks.get(ix).filter(|h| h.complete) else { return row };
        let button = |n: usize, label: &SharedString| {
            let view = view.clone();
            Button::new(SharedString::from(format!("hunk-{ix}-{n}")))
                .xsmall()
                .outline()
                .label(label.clone())
                .disabled(self.is_working(hunk))
                .on_click(move |_, window, cx| view.update(cx, |v, cx| v.press(ix, n, window, cx)))
        };
        if let Some((n, sure)) = self.asked.filter(|asked| asked.0 == ix).and_then(|(_, n)| Some((n, self.actions.get(n)?.sure.clone()?))) {
            let (keep, yes) = (view.clone(), view.clone());
            return row.child(Button::new(SharedString::from(format!("hunk-{ix}-keep"))).xsmall().outline().label("Keep").on_click(move |_, _, cx| keep.update(cx, |v, cx| v.keep(cx)))).child(
                Button::new(SharedString::from(format!("hunk-{ix}-sure"))).xsmall().danger().label(sure).on_click(move |event, window, cx| {
                    // a double click on the first button is no yes
                    if event.click_count() < 2 {
                        yes.update(cx, |v, cx| v.press(ix, n, window, cx));
                    }
                }),
            );
        }
        row.children(self.actions.iter().enumerate().map(|(n, action)| button(n, &action.label)))
    }

    /// No to what was asked.
    fn keep(&mut self, cx: &mut Context<Self>) {
        self.asked = None;
        cx.notify();
    }

    /// Whether the file can be opened from here ([`OpenFile`]).
    pub fn set_opens(&mut self, opens: bool, cx: &mut Context<Self>) {
        self.opens = opens;
        cx.notify();
    }

    /// Asks for the file at the change last gone to, or else at what is seen.
    pub fn open_here(&mut self, cx: &mut Context<Self>) {
        let Some(hunk) = self.current_hunk().or(self.hunks.first()).filter(|_| self.opens) else { return };
        let of = |h: &DiffHunk| match h.first.side() {
            DiffSide::Modified => h.first.line(),
            // (the lines before it are the same in both)
            DiffSide::Original => h.new_start + h.first.line().saturating_sub(h.old_start),
        };
        let seen = if self.current.is_none() { self.scrolled_to(cx) } else { None };
        let (path, line) = seen.map_or_else(|| (hunk.path.to_string(), of(hunk)), |at| (at.path().to_string(), at.line()));
        cx.emit(OpenFile { path, line: line.max(1) });
    }

    pub fn mode(&self, cx: &App) -> DiffMode {
        self.state.read(cx).mode()
    }

    pub fn set_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| s.set_mode(mode, cx));
        cx.notify();
    }

    /// Unfolds every unchanged line the patch has, or folds them again.
    pub fn set_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| if expanded { s.expand_unchanged(cx) } else { s.collapse_unchanged(cx) });
    }

    pub fn next_hunk(&mut self, cx: &mut Context<Self>) {
        self.step(true, cx);
    }

    pub fn previous_hunk(&mut self, cx: &mut Context<Self>) {
        self.step(false, cx);
    }

    /// To the hunk after (before) the one last gone to, or the lines in view; round past the ends.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.hunks.len();
        if n == 0 {
            return;
        }
        let ix = match self.current {
            Some(ix) if forward => (ix + 1) % n,
            Some(ix) => (ix + n - 1) % n,
            None => {
                let state = self.state.read(cx);
                let top = state.top_visible_line(DiffSide::Modified).and_then(|at| Some((state.files().iter().position(|f| f.path() == at.path())?, at.line())));
                let place = |h: &DiffHunk| (h.file, h.new_start);
                match top {
                    // the first lines in view are the first hunk's when nothing was scrolled
                    Some(top) if forward && place(&self.hunks[0]) < top => self.hunks.iter().position(|h| place(h) > top).unwrap_or(0),
                    Some(top) if !forward => self.hunks.iter().rposition(|h| place(h) < top).unwrap_or(n - 1),
                    _ if forward => 0,
                    _ => n - 1,
                }
            }
        };
        self.go_to_hunk(ix, cx);
    }

    pub fn go_to_hunk(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(first) = self.hunks.get(ix).map(|h| h.first.clone()) else { return };
        self.current = Some(ix);
        self.state.update(cx, |s, cx| s.scroll_to_line(first, cx));
        cx.notify();
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mode = self.mode(cx);
        let mode_button = |id: &'static str, label: &'static str, to: DiffMode, cx: &mut Context<Self>| {
            Button::new(id).xsmall().ghost().label(label).selected(mode == to).on_click(cx.listener(move |this, _, _, cx| this.set_mode(to, cx)))
        };
        // (the pictures of the editor's bar)
        let icon = |id: &'static str, icon: IconName, label: &'static str| IconButton::new(id, icon, label).size(ControlSize::Sm);
        let n = self.hunks.len();
        let place: SharedString = match self.current {
            Some(ix) => format!("{} of {n}", ix + 1).into(),
            None if n == 1 => "1 change".into(),
            None => format!("{n} changes").into(),
        };
        h_flex()
            .w_full()
            .px_3()
            .py_1()
            .gap_1()
            .text_sm()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(mode_button("unified", "Unified", DiffMode::Unified, cx))
            .child(mode_button("split", "Split", DiffMode::Split, cx))
            .child(div().flex_1())
            .child(div().pl_2().text_color(cx.theme().muted_foreground).child(place))
            .child(icon("previous-hunk", IconName::ChevronUp, "Previous change").on_click(cx.listener(|this, _, _, cx| this.previous_hunk(cx))))
            .child(icon("next-hunk", IconName::ChevronDown, "Next change").on_click(cx.listener(|this, _, _, cx| this.next_hunk(cx))))
            .child(icon("expand", IconName::ChevronsUpDown, "Expand all files").on_click(cx.listener(|this, _, _, cx| this.set_expanded(true, cx))))
            .child(icon("collapse", IconName::ChevronsDownUp, "Collapse all files").on_click(cx.listener(|this, _, _, cx| this.set_expanded(false, cx))))
            .child(icon("wrap", IconName::TextWrap, "Wrap long lines").selected(self.wrap).on_click(cx.listener(|this, _, _, cx| {
                this.wrap = !this.wrap;
                cx.notify();
            })))
            .when(self.opens, |bar| bar.child(Button::new("open-here").xsmall().ghost().label("Open").tooltip("Open the file here (O)").on_click(cx.listener(|this, _, _, cx| this.open_here(cx)))))
    }
}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut keys = KeyContext::default();
        keys.add(CONTEXT);
        if self.asked.is_some() {
            keys.add("DeckhandDiffAsks");
        }
        // (a letter is no key while the find field has the keyboard)
        if !self.finding().is_some_and(|bar| bar.read(cx).is_typing(window, cx)) {
            keys.add("DeckhandDiffReads");
        }
        let root = v_flex()
            .size_full()
            .bg(cx.theme().background)
            .key_context(keys)
            .on_action(cx.listener(|this, _: &OpenHere, _, cx| this.open_here(cx)))
            .on_action(cx.listener(|this, _: &KeepHunk, _, cx| this.keep(cx)))
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NextHunk, _, cx| this.next_hunk(cx)))
            .on_action(cx.listener(|this, _: &PreviousHunk, _, cx| this.previous_hunk(cx)));
        let said = self.message.clone().map(|(path, why)| (Some(path), why));
        let nothing = said.or_else(|| Some((None, self.error.clone().or_else(|| self.state.read(cx).files().is_empty().then(|| "No changes".into()))?)));
        if let Some((path, text)) = nothing {
            let ink = cx.theme().foreground;
            return root.items_center().justify_center().p_4().text_color(cx.theme().muted_foreground).children(path.map(|path| div().text_color(ink).child(path))).child(text);
        }
        let mut diff = Diff::new(&self.state).border_0().soft_wrap(self.wrap);
        if let Some((bar, _)) = &self.finding {
            let spans = bar.read(cx).marks().flat_map(|(range, current)| {
                let (ground, ink) = FindBar::colors(current, cx);
                self.text.spans(range).map(move |(at, span)| {
                    let span = DiffSpanHighlight::new(at.clone(), span).with_background(ground);
                    if let Some(ink) = ink { span.with_foreground(ink) } else { span }
                })
            });
            diff = diff.span_highlights(spans.collect::<Vec<_>>());
        }
        if !self.actions.is_empty() {
            // under each hunk's last change, which never folds; the annotation's id is its number
            let (hunks, view) = (self.hunks.clone(), cx.entity());
            diff = diff.annotations(self.hunks.iter().enumerate().map(|(ix, h)| DiffAnnotation::line(("hunk", ix), h.last.clone()))).render_annotation(move |at, _, cx| {
                let ix = (0..hunks.len()).find(|ix| *at.id() == ("hunk", *ix).into()).unwrap_or(0);
                view.read(cx).hunk_buttons(ix, &view)
            });
        }
        root.child(self.toolbar(cx)).children(self.finding().cloned()).child(div().flex_1().min_h_0().w_full().child(diff))
    }
}
