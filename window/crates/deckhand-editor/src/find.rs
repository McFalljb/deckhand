//! Find: in the code editor, in a Markdown preview and in a diff. The bar has the fields, the matches and
//! which of them is the current one; who shows it says what text to look in, and draws the matches.

use std::ops::Range;
use std::rc::Rc;

use deckhand_kit::{Button, ControlSize, IconButton, Input, KitThemeExt as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Escape, IndentInline, InputEvent, InputState, OutdentInline};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, Focusable as _, Hsla, Subscription, Task, Window, div, px};
use regex::{Regex, RegexBuilder};

/// More matches than this are not marked, stepped through or counted. (Replace all replaces them all.)
const MATCHES_MAX: usize = 10_000;

/// What is looked for.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

impl Query {
    /// None: nothing is looked for.
    fn pattern(&self) -> Option<Result<Regex, String>> {
        if self.text.is_empty() {
            return None;
        }
        let text = if self.regex { format!("(?:{})", self.text) } else { regex::escape(&self.text) };
        // (not from inside a word, unless what is looked for has no letter there)
        let text = if self.word { format!(r"(?:\b{{start-half}}|\b){text}(?:\b{{end-half}}|\b)") } else { text };
        let made = RegexBuilder::new(&text).case_insensitive(!self.case).multi_line(true).crlf(true).build();
        Some(made.map_err(|why| match (why, Regex::new(&self.text)) {
            (regex::Error::CompiledTooBig(_), _) => "The pattern is too large".into(),
            // (in the words of the user's own pattern: the last line of the error says what is wrong)
            (_, Err(why)) => why.to_string().lines().last().unwrap_or_default().trim().trim_start_matches("error: ").to_owned(),
            (why, Ok(_)) => why.to_string(),
        }))
    }
}

/// Where `query` is in `text`, in its order, and whether there is more; only what is all in one of `within`,
/// if there are any. An empty match is none.
fn matches(text: &str, query: &Query, within: &[Range<usize>]) -> Result<(Vec<Range<usize>>, bool), String> {
    let Some(pattern) = query.pattern() else { return Ok(Default::default()) };
    let pattern = pattern?;
    let mut found: Vec<Range<usize>> = pattern.find_iter(text).map(|m| m.range()).filter(|m| !m.is_empty() && inside(m, within)).take(MATCHES_MAX + 1).collect();
    let more = found.len() > MATCHES_MAX;
    found.truncate(MATCHES_MAX);
    Ok((found, more))
}

fn inside(m: &Range<usize>, within: &[Range<usize>]) -> bool {
    within.is_empty() || within.iter().any(|w| w.start <= m.start && m.end <= w.end)
}

/// What takes the place of each match of `query` in `text`: of all of them, or of the one that is `only`.
/// `with` of a regular expression has its groups ($1, ${name}, $$), \n and \t.
pub fn replacements(text: &str, query: &Query, with: &str, within: &[Range<usize>], only: Option<&Range<usize>>) -> Vec<(Range<usize>, String)> {
    let Some(Ok(pattern)) = query.pattern() else { return Vec::new() };
    let with = if query.regex { with.replace("\\n", "\n").replace("\\t", "\t") } else { with.to_owned() };
    let from = only.map_or(0, |only| only.start);
    let mut out = Vec::new();
    let mut at = from;
    while let Some(groups) = pattern.captures_at(text, at) {
        let m = groups.get(0).expect("the whole match").range();
        if only.is_some_and(|only| *only != m) {
            break;
        }
        if m.is_empty() {
            let Some(next) = text[m.end..].chars().next() else { break };
            at = m.end + next.len_utf8();
            continue;
        }
        at = m.end;
        if inside(&m, within) {
            let mut new = String::new();
            if query.regex {
                groups.expand(&with, &mut new)
            } else {
                new.push_str(&with)
            }
            out.push((m, new));
        }
        if only.is_some() {
            break;
        }
    }
    out
}

pub enum FindEvent {
    /// Something else is looked for: give the bar the text to look in ([`FindBar::look`]).
    Asked,
    /// The matches are others: draw them. `goes`: and show the current one.
    Found {
        goes: bool,
    },
    /// The user goes to the match after, or before.
    Step {
        back: bool,
    },
    Replace {
        all: bool,
    },
    /// Look only in what is selected, or in everything again.
    Within(bool),
    Closed,
}

/// The current match, with the matches around it.
pub struct FindBar {
    field: Entity<InputState>,
    with: Entity<InputState>,
    case: bool,
    word: bool,
    regex: bool,
    /// Whether the text it is over can be changed, and the field for that is open.
    replaces: Option<bool>,
    /// Whether there is a selection to look in, and it is on.
    within: Option<bool>,
    found: Rc<Vec<Range<usize>>>,
    more: bool,
    current: Option<usize>,
    why: Option<String>,
    looking: Option<Task<()>>,
    _events: [Subscription; 2],
}

impl EventEmitter<FindEvent> for FindBar {}

impl FindBar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        let with = cx.new(|cx| InputState::new(window, cx).placeholder("Replace with"));
        let _events = [
            cx.subscribe(&field, |_, _, event: &InputEvent, cx| match event {
                InputEvent::Change => cx.emit(FindEvent::Asked),
                InputEvent::PressEnter { shift, .. } => cx.emit(FindEvent::Step { back: *shift }),
                _ => {}
            }),
            cx.subscribe(&with, |_, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { secondary, .. } = event {
                    cx.emit(FindEvent::Replace { all: *secondary });
                }
            }),
        ];
        Self { field, with, case: false, word: false, regex: false, replaces: None, within: None, found: Rc::default(), more: false, current: None, why: None, looking: None, _events }
    }

    /// Takes the keyboard. `selected`: what is looked for, when it is some of one line.
    pub fn show(&mut self, selected: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| {
            if !selected.is_empty() && !selected.contains('\n') {
                field.set_value(selected.to_owned(), window, cx);
            }
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        cx.emit(FindEvent::Asked);
        cx.notify();
    }

    /// Whether what it is over can be changed; `open`: and the field for that is there.
    pub fn set_replaces(&mut self, can: bool, open: bool, cx: &mut Context<Self>) {
        self.replaces = can.then_some(open);
        cx.notify();
    }

    /// Whether there is a selection to look in, and it is looked in.
    pub fn set_within(&mut self, within: Option<bool>, cx: &mut Context<Self>) {
        self.within = within;
        cx.notify();
    }

    /// Whether the keyboard writes in one of its fields.
    pub fn is_typing(&self, window: &Window, cx: &App) -> bool {
        [&self.field, &self.with].iter().any(|field| field.focus_handle(cx).is_focused(window))
    }

    pub fn query(&self, cx: &App) -> Query {
        Query { text: self.field.read(cx).value().to_string(), case: self.case, word: self.word, regex: self.regex }
    }

    pub fn replacement(&self, cx: &App) -> String {
        self.with.read(cx).value().to_string()
    }

    pub fn found(&self) -> &Rc<Vec<Range<usize>>> {
        &self.found
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    pub fn current_match(&self) -> Option<Range<usize>> {
        self.found.get(self.current?).cloned()
    }

    /// Each match, and whether it is the current one.
    pub fn marks(&self) -> impl Iterator<Item = (Range<usize>, bool)> {
        self.found.iter().cloned().enumerate().map(|(ix, range)| (range, Some(ix) == self.current))
    }

    /// The ground of a match, and the ink on it when that is not the text's own. The current one's ink is the page's ground.
    pub fn colors(current: bool, cx: &App) -> (Hsla, Option<Hsla>) {
        let p = cx.kit().palette();
        if current { (p.status.warning.hsla(), Some(p.bg.base.hsla())) } else { (p.status.warning_subtle.hsla(), None) }
    }

    /// Looks in `text`, beside this thread; what was asked before is of no more use. The current match is
    /// the first from `near` on, and round the end. `goes`: it is to be shown.
    pub fn look(&mut self, text: impl FnOnce() -> String + Send + 'static, within: Vec<Range<usize>>, near: usize, goes: bool, cx: &mut Context<Self>) {
        let query = self.query(cx);
        let found = cx.background_spawn(async move { matches(&text(), &query, &within) });
        self.looking = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                this.why = found.as_ref().err().cloned();
                let (found, more) = found.unwrap_or_default();
                this.current = (!found.is_empty()).then(|| found.partition_point(|m| m.start < near) % found.len());
                (this.found, this.more) = (Rc::new(found), more);
                this.looking = None;
                cx.emit(FindEvent::Found { goes });
                cx.notify();
            });
        }));
    }

    /// To the match after what is at `from` (before it), and round the ends.
    pub fn step(&mut self, back: bool, from: Range<usize>, cx: &mut Context<Self>) {
        let n = self.found.len();
        if n == 0 {
            return;
        }
        self.current = Some(if back { (self.found.partition_point(|m| m.end <= from.start) + n - 1) % n } else { self.found.partition_point(|m| m.start < from.end) % n });
        cx.emit(FindEvent::Found { goes: true });
        cx.notify();
    }

    /// To the match after the current one, or before it.
    pub fn step_on(&mut self, back: bool, cx: &mut Context<Self>) {
        let from = self.current_match().unwrap_or_default();
        self.step(back, from, cx);
    }

    /// "2 of 5"
    fn count(&self, cx: &App) -> String {
        match (&self.why, self.current, self.found.len()) {
            (Some(why), ..) => why.clone(),
            _ if self.field.read(cx).value().is_empty() => String::new(),
            (None, Some(at), n) => format!("{} of {n}{}", at + 1, if self.more { "+" } else { "" }),
            (None, None, _) if self.looking.is_some() => String::new(),
            (None, None, _) => "No matches".into(),
        }
    }

    fn other_field(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (from, to) = if forward { (&self.field, &self.with) } else { (&self.with, &self.field) };
        if self.replaces == Some(true) && from.focus_handle(cx).is_focused(window) {
            cx.stop_propagation();
            to.update(cx, |field, cx| {
                field.focus(window, cx);
                field.select_all(window, cx);
            });
        }
    }

    fn turn(&mut self, which: fn(&mut Self) -> &mut bool, cx: &mut Context<Self>) {
        let on = which(self);
        *on = !*on;
        cx.emit(FindEvent::Asked);
        cx.notify();
    }
}

impl Render for FindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (gap, inset, text) = (px(cx.kit().spacing().xs), px(cx.kit().spacing().md), px(cx.kit().typography().sm));
        let (muted, danger, edge) = (cx.kit().palette().text.muted.hsla(), cx.kit().palette().status.danger.hsla(), cx.kit().palette().border.default.hsla());
        let none = self.found.is_empty();
        let icon = |id: &'static str, icon: IconName, label: &'static str| IconButton::new(id, icon, label).size(ControlSize::Sm);
        let field = |state: &Entity<InputState>, label: &'static str| div().flex_initial().w(px(360.)).min_w_0().child(Input::new(state).size(ControlSize::Sm).accessibility_label(label)); // kit-lint-allow: no-raw-size (a field's widest)
        let row = || h_flex().w_full().gap(gap);
        let first = row()
            .child(field(&self.field, "Find"))
            .child(icon("find-case", IconName::CaseSensitive, "Match case").selected(self.case).on_click(cx.listener(|this, _, _, cx| this.turn(|b| &mut b.case, cx))))
            .child(icon("find-word", IconName::WholeWord, "Whole word").selected(self.word).on_click(cx.listener(|this, _, _, cx| this.turn(|b| &mut b.word, cx))))
            .child(icon("find-regex", IconName::Regex, "Regular expression").selected(self.regex).on_click(cx.listener(|this, _, _, cx| this.turn(|b| &mut b.regex, cx))))
            .when_some(self.within, |row, on| {
                row.child(icon("find-within", IconName::SquareDashedText, "Only in the selection").selected(on).on_click(cx.listener(move |_, _, _, cx| cx.emit(FindEvent::Within(!on)))))
            })
            .child(icon("find-previous", IconName::ChevronUp, "Previous match").disabled(none).on_click(cx.listener(|_, _, _, cx| cx.emit(FindEvent::Step { back: true }))))
            .child(icon("find-next", IconName::ChevronDown, "Next match").disabled(none).on_click(cx.listener(|_, _, _, cx| cx.emit(FindEvent::Step { back: false }))))
            .child(
                div()
                    .id("find-count")
                    .map(|count| if self.why.is_some() { count.min_w_0().truncate() } else { count.flex_none() })
                    .text_color(if self.why.is_some() { danger } else { muted })
                    .child(self.count(cx)),
            )
            .child(div().flex_1())
            .when_some(self.replaces, |row, open| {
                row.child(icon("find-replaces", IconName::Replace, "Replace").selected(open).on_click(cx.listener(move |this, _, _, cx| this.set_replaces(true, !open, cx))))
            })
            .child(icon("find-close", IconName::X, "Close").on_click(cx.listener(|_, _, _, cx| cx.emit(FindEvent::Closed))));
        let second = (self.replaces == Some(true)).then(|| {
            let does = |id: &'static str, label: &'static str, all: bool, cx: &mut Context<Self>| {
                Button::new(id).size(ControlSize::Sm).label(label).disabled(none).on_click(cx.listener(move |_, _, _, cx| cx.emit(FindEvent::Replace { all })))
            };
            row().child(field(&self.with, "Replace with")).child(does("replace-one", "Replace", false, cx)).child(does("replace-all", "Replace all", true, cx))
        });
        v_flex()
            .id("find-bar")
            .flex_none()
            .w_full()
            .px(inset)
            .py(gap)
            .gap(gap)
            .text_size(text)
            .border_b_1()
            .border_color(edge)
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(FindEvent::Closed);
            }))
            // from one field to the other; from there Tab goes on, to the buttons
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| this.other_field(true, window, cx)))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| this.other_field(false, window, cx)))
            .child(first)
            .children(second)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(text: &str, flags: &str) -> Query {
        Query { text: text.into(), case: flags.contains('c'), word: flags.contains('w'), regex: flags.contains('r') }
    }

    #[test]
    fn it_finds_text_words_and_patterns() {
        let text = "Foo foo_bar foo.\r\nfo+ é(x) FOO\r\n";
        let found = |q: &str, flags: &str| matches(text, &query(q, flags), &[]).map(|(m, _)| m.into_iter().map(|r| &text[r]).collect::<Vec<_>>());
        assert_eq!(found("foo", "").unwrap(), ["Foo", "foo", "foo", "FOO"]);
        assert_eq!(found("foo", "c").unwrap(), ["foo", "foo"]);
        assert_eq!(found("foo", "cw").unwrap(), ["foo"]);
        assert_eq!(found("fo+", "").unwrap(), ["fo+"], "no pattern unless it is asked for");
        assert_eq!(found("(x)", "w").unwrap(), ["(x)"], "a word's edge is only beside a letter");
        assert_eq!(found("fo+", "r").unwrap(), ["Foo", "foo", "foo", "fo", "FOO"]);
        assert_eq!(found("^fo+|foo$", "r").unwrap(), ["Foo", "fo", "FOO"], "lines have ends, of either kind");
        assert_eq!(found("a|b*", "rc").unwrap(), ["b", "a"], "an empty match is none");
        assert_eq!(found("", "r").unwrap(), [""; 0]);
        assert!(found("(", "r").unwrap_err().contains("unclosed group"));
        // in a selection only
        assert_eq!(matches(text, &query("foo", ""), &[2..14, 18..30]).unwrap().0, vec![4..7]);
        let many = "ab".repeat(MATCHES_MAX + 1);
        let (some, more) = matches(&many, &query("a", ""), &[]).unwrap();
        assert_eq!((some.len(), more), (MATCHES_MAX, true));
    }

    /// Replacing all of a text's matches is what the regex crate makes of them; one is one of those.
    #[test]
    fn a_replacement_has_the_groups() {
        let text = "a1 b22 é a3\n";
        for (q, flags, with) in [(r"([a-z])(\d+)", "r", "$2$1"), ("a", "", "$1\\n"), (r"(?<n>\d)", "r", "<${n}>\\n$$")] {
            let q = query(q, flags);
            let all = replacements(text, &q, with, &[], None);
            let mut out = text.to_owned();
            for (range, new) in all.iter().rev() {
                out.replace_range(range.clone(), new);
            }
            let want = if q.regex { Regex::new(&q.text).unwrap().replace_all(text, with.replace("\\n", "\n")).into_owned() } else { text.replace(&q.text, with) };
            assert_eq!(out, want);
            assert_eq!(all.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(), matches(text, &q, &[]).unwrap().0);
            for one in all {
                let found = one.0.clone();
                assert_eq!(replacements(text, &q, with, &[], Some(&found)), [one]);
            }
        }
        let part = 0..1;
        assert_eq!(replacements(text, &query("a", ""), "x", std::slice::from_ref(&part), None), [(0..1, "x".into())]);
        assert_eq!(replacements(text, &query("a", ""), "x", &[], Some(&(3..4))), []);
    }
}
