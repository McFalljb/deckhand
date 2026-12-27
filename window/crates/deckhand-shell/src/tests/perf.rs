//! The frame budget: what one change from the core costs in the script and in the element tree.

use std::time::{Duration, Instant};

use super::*;

/// An unoptimized build says nothing about the shipped one: there, that every panel follows every change is
/// what is tested, not how fast.
const FRAMES: usize = if cfg!(debug_assertions) { 40 } else { 600 };
const WARM_UP: usize = if cfg!(debug_assertions) { 10 } else { 200 };
const BUDGET: Duration = Duration::from_micros(1500);

fn sessions(tick: usize) -> Value {
    let mark = |i: usize| ["working", "quiet", "waiting"][(i + if i % 10 == tick % 10 { tick } else { 0 }) % 3];
    let one = |i: usize| {
        let mut row = session(i as u32, &format!("Session {i}"));
        row["mark"] = mark(i).into();
        row["tabs"] = json!([format!("tab_{}", i * 10), format!("tab_{}", i * 10 + 1)]);
        (format!("ses_{i}"), row)
    };
    Value::Object((1..=40).map(one).collect())
}

const PANELS: [&str; 4] = ["sidebar", "work", "inspector", "status"];
/// Every panel says how often it was drawn: a change that one of them does not follow costs less.
const DRAWN: &str = ".child(text(`drawn ${renders}`))";

/// A desk: 40 sessions in the sidebar, a tab strip and a surface, an inspector, a status bar.
fn desk() -> Vec<(String, String)> {
    let sidebar = panel(
        "this.sessions = watch((s) => s.views.sessions); this.at = watch((s) => s.views.desk?.session);",
        r#"ui.Panel.new().child(ui.Section.new("Sessions").count(Object.keys(this.sessions.value ?? {}).length)).child(ui.ScrollArea.new("list").children(Object.values(this.sessions.value ?? {}).map((s) =>
            ui.Row.new().inset("sm", "xs").spacing("sm").selected(s.session === this.at.value).on_click(() => command({ type: "session.focus", session: s.session }))
              .child(ui.Icon.new("claude").size("sm")).child(ui.Text.new(s.title)).child(ui.StatusPill.new(s.mark === "working" ? "success" : s.mark === "waiting" ? "warning" : "neutral", s.mark)))))"#,
    );
    let work = panel(
        "this.tabs = watch((s) => s.views.tabs);",
        r#"ui.Stack.new().size_full().child(ui.Row.new().spacing("xs").children(Object.values(this.tabs.value ?? {}).map((t) => ui.Button.new(`tab-${t.tab}`).label(t.title).variant("ghost")))).child(deckhand.Surface.new("term", { kind: "terminal" }))"#,
    );
    let inspector = panel(
        "this.jobs = watch((s) => s.views.docs);",
        r#"ui.Panel.new().child(text(this.jobs.value?.doc_1?.rev)).children(Object.values(this.jobs.value ?? {}).map((j) => ui.Card.new().child(ui.Text.new(j.path).weight("semibold")).child(ui.KeyValueRow.new("Progress", `${j.rev}%`)).child(ui.Badge.new(j.disk).tone("info"))))"#,
    );
    let status = panel(
        "this.unread = watch((s) => s.views.jobs?.unread); this.usage = watch((s) => s.views.navigation?.drawer_width);",
        r#"ui.Row.new().inset("md", "xs").spacing("md").child(ui.Text.new(`${this.unread.value} unread`).size("sm").ink("muted")).child(ui.Text.new(`${this.usage.value} tokens`).size("sm").mono())"#,
    );
    let panels = [("sidebar", "sidebar", sidebar), ("work", "work", work), ("inspector", "inspector", inspector), ("status", "status_bar", status)];
    panels.into_iter().flat_map(|(name, slot, main)| in_slot(name, slot, &main.replace("; }\n}", &format!("{DRAWN}; }}\n}}")))).collect()
}

fn moved(tick: usize) -> Value {
    let doc = |i: usize| {
        (
            format!("doc_{i}"),
            json!({ "doc": format!("doc_{i}"), "path": format!("/job/{i}"), "rev": (tick + i) % 101, "disk": "same", "line_end": "lf", "readonly": false, "tabs": [], "recovery": "kept" }),
        )
    };
    let tab = |id: usize, title: String| {
        (
            format!("tab_{id}"),
            json!({ "tab": format!("tab_{id}"), "session": "ses_1", "title": title, "mark": "quiet", "unseen": false, "placement": "host", "preview": false, "pinned": false, "shows": { "kind": "shell", "state": "at_prompt" } }),
        )
    };
    json!({
        "sessions": sessions(tick), "desk": { "session": "ses_1", "tab": "tab_10" }, "jobs": { "unread": tick % 7 }, "docs": (1..7).map(doc).collect::<Map<_, _>>(),
        // the title of a terminal follows what runs in it
        "tabs": Map::from_iter([tab(10, format!("claude {tick}")), tab(11, "zsh".into())]), "navigation": { "left_open": true, "right_open": true, "drawer_width": tick * 1000 },
    })
}

/// A busy machine spoils a round, as when it moves the test to a slow core; a slow shell spoils all.
const ROUNDS: usize = 3;
/// A frame that ran this much less than it took was interrupted: the system gave the processor to
/// another program. Its time says how busy the machine is, not what the shell costs.
const INTERRUPTED: Duration = Duration::from_micros(50);

/// A change of every panel at once: the delta into the stores, each view's script, and the elements
/// GPUI gets from it. That is what the scripts cost over a window in Rust, and what the budget is for.
/// The whole frame, with the controls' own drawing, layout and painting, is printed beside it, and so
/// is every frame with the interrupted ones. What the engine does itself, as collecting garbage, is
/// work of this thread and counts.
#[test]
fn perf_a_change_of_every_panel_stays_in_the_frame_budget() {
    let mut rig = Rig::new(&desk(), &[]);
    rig.full(moved(0));
    assert_eq!(rig.problems(), json!({}));

    let mut ticks = 1..;
    let mut round = |rig: &mut Rig, count: usize| -> Vec<Frame> { ticks.by_ref().take(count).map(|tick| change(rig, tick)).collect() };
    round(&mut rig, WARM_UP);
    let drawn_before = PANELS.map(|name| drawn(&mut rig, name));
    let rounds = if cfg!(debug_assertions) { 1 } else { ROUNDS };
    let fits = (0..rounds).any(|_| {
        let frames = round(&mut rig, FRAMES);
        let calm: Vec<&Frame> = frames.iter().filter(|frame| frame.whole.saturating_sub(frame.ran) < INTERRUPTED).collect();
        shown("scripts and elements, every frame", frames.iter().map(|frame| frame.scripts));
        // too few to say
        if calm.len() * 2 < FRAMES {
            return false;
        }
        shown("whole frame, not interrupted", calm.iter().map(|frame| frame.whole));
        shown("scripts and elements, not interrupted", calm.iter().map(|frame| frame.scripts)) < BUDGET
    });
    let drawn_now = PANELS.map(|name| drawn(&mut rig, name));
    let changes = ticks.start - 1 - WARM_UP;
    assert_eq!(std::array::from_fn(|i| drawn_now[i] - drawn_before[i]), [changes; 4], "each of {PANELS:?} at every change");
    assert!(fits || cfg!(debug_assertions), "p99 is over {BUDGET:?} in each of {ROUNDS} rounds");
}

/// How often the panel was drawn, as it says itself.
fn drawn(rig: &mut Rig, name: &str) -> usize {
    let tree = rig.tree(name);
    tree.split_once("drawn ").and_then(|(_, rest)| rest.split('"').next()?.parse().ok()).unwrap_or_else(|| panic!("{name}: {tree}"))
}

struct Frame {
    scripts: Duration,
    whole: Duration,
    /// How much of `whole` this thread had the processor.
    ran: Duration,
}

/// Prints the times and gives their 99th percentile.
fn shown(what: &str, times: impl Iterator<Item = Duration>) -> Duration {
    let mut times: Vec<Duration> = times.collect();
    times.sort();
    let at = |share: f64| times[((times.len() as f64 * share) as usize).min(times.len() - 1)];
    println!("{} changes of 4 panels with 40 sessions; {what}: p50 {:?}, p99 {:?}, max {:?}", times.len(), at(0.5), at(0.99), at(1.));
    at(0.99)
}

/// One change of every panel.
fn change(rig: &mut Rig, tick: usize) -> Frame {
    let now = views_of(moved(tick));
    let shell = rig.shell.clone();
    let (started, cpu) = (Instant::now(), time_budget::ran());
    // GPUI's test build draws a changed window before `update_window` returns: the message is timed
    // inside it, and the scripts of that draw by the runtime
    let (told, before) = rig
        .cx
        .update_window(rig.window, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                let before = shell.script_time();
                shell.came(core(), shell.views().diff(&now).map(Box::new));
                shell.step(core(), &now, cx);
                shell.flush(window, cx);
                (started.elapsed(), before)
            })
        })
        .unwrap();
    let (whole, ran) = (started.elapsed(), time_budget::ran() - cpu);
    let after = rig.cx.update(|cx| shell.read(cx).script_time());
    assert!(after > before, "the change was drawn in the time that was taken");
    debug_assert!(rig.tree("inspector").contains(&format!("\"{}\"", (tick + 1) % 101)), "every panel followed");
    Frame { scripts: told + (after - before), whole, ran }
}
