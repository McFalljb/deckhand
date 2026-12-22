//! How long the window takes: the core's views into the stores, each panel's drawing and each command's
//! way to the core and back. It is only written down: a script that wants it asks (`perfSnapshot()`),
//! and nothing is drawn again for it.

use std::{
    cell::Cell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{AnyElement, App, Bounds, Context, Element, ElementId, Entity, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Render, SharedString, ViewElement, Window};
use gpui_shell::{ScriptView, ShellRuntime};
use serde_json::{Value, json};

use crate::provider::Link;

/// What `p50_ms`, `p95_ms` and `max_ms` are of: the last so many.
const KEPT: usize = 128;
/// A script names the commands it sends: names past these are one, `other`.
const NAMES: usize = 256;
/// One name is in the log no more often than this.
const SAY_EVERY: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Timing {
    /// The views of one turn, from the core's text until every script has heard of them.
    Frame,
    /// One panel in one frame that it was drawn again for: its script, elements, layout and painting.
    Panel,
    /// A command until the core's first answer.
    Command,
}

impl Timing {
    /// More than this is slow.
    fn budget_ms(self) -> f64 {
        match self {
            Self::Frame | Self::Panel => 16.,
            Self::Command => 50.,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Frame => "update",
            Self::Panel => "panel",
            Self::Command => "command",
        }
    }
}

#[derive(Default)]
struct Series {
    kept: VecDeque<f64>,
    count: u64,
    slow: u64,
    said: Option<Instant>,
    /// Slow ones since then.
    unsaid: u64,
}

impl Series {
    fn stats(&self) -> Value {
        let mut sorted: Vec<f64> = self.kept.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        // the smallest that so many of a hundred are not above
        let at = |percent: usize| sorted.get((sorted.len() * percent).div_ceil(100).saturating_sub(1)).copied().unwrap_or(0.);
        json!({ "p50_ms": at(50), "p95_ms": at(95), "max_ms": at(100), "last_ms": self.kept.back().copied().unwrap_or(0.), "count": self.count, "slow_count": self.slow })
    }
}

#[derive(Default)]
pub(crate) struct Telemetry {
    frames: Series,
    panels: BTreeMap<String, Series>,
    commands: BTreeMap<String, Series>,
}

impl Telemetry {
    /// What the log should say of it, if anything.
    #[must_use]
    pub fn record(&mut self, timing: Timing, name: &str, took: Duration, now: Instant) -> Option<String> {
        let all = match timing {
            Timing::Frame => None,
            Timing::Panel => Some(&mut self.panels),
            Timing::Command => Some(&mut self.commands),
        };
        let (name, series) = match all {
            None => (name, &mut self.frames),
            Some(all) => {
                let name = if all.contains_key(name) || all.len() < NAMES { name } else { "other" };
                (name, all.entry(name.into()).or_default())
            }
        };
        let ms = took.as_micros() as f64 / 1000.;
        if series.kept.len() == KEPT {
            series.kept.pop_front();
        }
        series.kept.push_back(ms);
        series.count += 1;
        if ms <= timing.budget_ms() {
            return None;
        }
        series.slow += 1;
        if series.said.is_some_and(|said| now.duration_since(said) < SAY_EVERY) {
            series.unsaid += 1;
            return None;
        }
        series.said = Some(now);
        let more = match std::mem::take(&mut series.unsaid) {
            0 => String::new(),
            more => format!(", and {more} more since the last one said"),
        };
        Some(format!("Deckhand: slow {} {name:?}: {ms:.1} ms, over {} ms{more}", timing.name(), timing.budget_ms()))
    }

    /// `PerfSnapshot` in `deckhand.d.ts`.
    pub fn snapshot(&self) -> Value {
        let each = |all: &BTreeMap<String, Series>, key: &str| -> Value {
            let named = |(name, series): (&String, &Series)| {
                let mut stats = series.stats();
                stats[key] = name.as_str().into();
                stats
            };
            all.iter().map(named).collect()
        };
        json!({ "frames": self.frames.stats(), "panels": each(&self.panels, "name"), "commands": each(&self.commands, "type") })
    }
}

/// A panel's own view, and how long each frame takes that draws it again. It is a view itself: GPUI draws
/// one that changed again without what is around it, which would not hear of it.
pub(crate) struct TimedPanel {
    pub link: Rc<Link>,
    pub name: SharedString,
    /// Whose scripts draw it.
    pub runtime: Rc<ShellRuntime>,
    pub view: Entity<ScriptView>,
    /// It is laid out by itself: the time between its layout's request and its prepaint is its own.
    pub alone: Cell<bool>,
}

impl Render for TimedPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Timed {
            link: self.link.clone(),
            name: self.name.clone(),
            runtime: self.runtime.clone(),
            // not as an entity, which GPUI would draw again without this
            child: ViewElement::new(self.view.clone()).into_any_element(),
            alone: self.alone.get(),
            asked: None,
            took: Duration::ZERO,
            drawn: false,
        }
    }
}

struct Timed {
    link: Rc<Link>,
    name: SharedString,
    runtime: Rc<ShellRuntime>,
    child: AnyElement,
    alone: bool,
    /// When its layout was asked for.
    asked: Option<Instant>,
    took: Duration,
    /// Not only what it drew before, once more.
    drawn: bool,
}

impl Timed {
    fn time<R>(&mut self, started: Instant, body: impl FnOnce(&mut AnyElement) -> R) -> R {
        let draws = |runtime: &ShellRuntime| {
            let all = runtime.read_metrics();
            (all.script_renders(), all.materializations())
        };
        let before = draws(&self.runtime);
        let out = body(&mut self.child);
        self.took += started.elapsed();
        self.drawn |= draws(&self.runtime) != before;
        out
    }
}

impl Element for Timed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let now = Instant::now();
        let layout = self.time(now, |child| child.request_layout(window, cx));
        self.asked = self.alone.then_some(now);
        (layout, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let started = match self.asked {
            Some(asked) => {
                self.took = Duration::ZERO; // (all of it is since then)
                asked
            }
            None => Instant::now(),
        };
        self.time(started, |child| child.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.time(Instant::now(), |child| child.paint(window, cx));
        if self.drawn {
            self.link.took(Timing::Panel, &self.name, self.took);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn the_times_are_of_the_last_ones_and_the_counts_of_all() {
        let (mut all, now) = (Telemetry::default(), Instant::now());
        assert_eq!(all.snapshot(), json!({ "frames": { "p50_ms": 0., "p95_ms": 0., "max_ms": 0., "last_ms": 0., "count": 0, "slow_count": 0 }, "panels": [], "commands": [] }));
        for ms in (1..=20).rev() {
            let _ = all.record(Timing::Panel, "work", MS * ms, now);
        }
        assert_eq!(all.snapshot()["panels"], json!([{ "name": "work", "p50_ms": 10., "p95_ms": 19., "max_ms": 20., "last_ms": 1., "count": 20, "slow_count": 4 }]), "16 ms is in time");
        for _ in 0..KEPT {
            let _ = all.record(Timing::Panel, "work", Duration::from_micros(2500), now);
        }
        assert_eq!(all.snapshot()["panels"], json!([{ "name": "work", "p50_ms": 2.5, "p95_ms": 2.5, "max_ms": 2.5, "last_ms": 2.5, "count": 20 + KEPT, "slow_count": 4 }]));

        for ms in [16, 17] {
            let _ = all.record(Timing::Frame, "views", MS * ms, now);
        }
        for ms in [50, 51] {
            let _ = all.record(Timing::Command, "open_file", MS * ms, now);
        }
        let shown = all.snapshot();
        assert_eq!(shown["commands"][0]["type"], "open_file");
        for (of, max) in [(&shown["frames"], 17.), (&shown["commands"][0], 51.)] {
            assert_eq!((&of["count"], &of["slow_count"], &of["max_ms"]), (&json!(2), &json!(1), &json!(max)));
        }
    }

    #[test]
    fn a_slow_one_is_said_but_not_each_time() {
        let (mut all, start) = (Telemetry::default(), Instant::now());
        let mut said = |name: &str, ms: u32, after: Duration| all.record(Timing::Command, name, MS * ms, start + after);
        assert_eq!(said("open_file", 50, Duration::ZERO), None);
        assert_eq!(said("open_file", 63, Duration::ZERO).unwrap(), "Deckhand: slow command \"open_file\": 63.0 ms, over 50 ms");
        assert_eq!(said("open_file", 70, SAY_EVERY / 2), None);
        assert!(said("close_tab", 70, SAY_EVERY / 2).is_some(), "another has its own turn");
        assert!(said("open_file", 80, SAY_EVERY).unwrap().ends_with("80.0 ms, over 50 ms, and 1 more since the last one said"));
        assert!(said("open_file", 80, SAY_EVERY * 2).unwrap().ends_with("over 50 ms"));
    }

    #[test]
    fn a_script_cannot_fill_it_with_names() {
        let mut all = Telemetry::default();
        for i in 0..NAMES * 2 {
            let _ = all.record(Timing::Command, &format!("made up {i}"), MS, Instant::now());
        }
        assert_eq!((all.commands.len(), all.commands["other"].count), (NAMES + 1, NAMES as u64));
    }
}
