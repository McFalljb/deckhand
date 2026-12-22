//! The frame budget: what one change from the core costs in the script and in the element tree.

use std::time::{Duration, Instant};

use super::*;

const FRAMES: usize = 600;
const WARM_UP: usize = 200;
const BUDGET: Duration = Duration::from_micros(1500);

fn sessions(tick: usize) -> Value {
    let status = |i: usize| ["running", "idle", "waiting"][(i + if i % 10 == tick % 10 { tick } else { 0 }) % 3];
    (0..40).map(|i| json!({ "id": i, "title": format!("Session {i}"), "agent": "claude", "status": status(i), "unread": i % 3, "cwd": format!("/work/project-{}", i % 8), "tabs": [{ "id": i * 10, "title": "claude" }, { "id": i * 10 + 1, "title": "zsh" }] })).collect()
}

const PANELS: [&str; 4] = ["sidebar", "work", "inspector", "status"];
/// Every panel says how often it was drawn: a change that one of them does not follow costs less.
const DRAWN: &str = ".child(text(`drawn ${renders}`))";

/// A desk: 40 sessions in the sidebar, a tab strip and a surface, an inspector, a status bar.
fn desk() -> Vec<(String, String)> {
    let sidebar = panel(
        "this.sessions = watch((s) => s.sessions.open ?? []); this.at = watch((s) => s.sessions.current);",
        r#"ui.Panel.new().child(ui.Section.new("Sessions").count(this.sessions.value.length)).child(ui.ScrollArea.new("list").children(this.sessions.value.map((s) =>
            ui.Row.new().inset("sm", "xs").spacing("sm").selected(s.id === this.at.value).on_click(() => command({ type: "focus_session", session_id: s.id }))
              .child(ui.Icon.new(s.agent).size("sm")).child(ui.Text.new(s.title)).child(ui.StatusPill.new(s.status === "running" ? "success" : s.status === "waiting" ? "warning" : "neutral", s.status)))))"#,
    );
    let work = panel(
        "this.tabs = watch((s) => s.sessions.open?.[s.sessions.current ?? 0]?.tabs ?? []);",
        r#"ui.Stack.new().size_full().child(ui.Row.new().spacing("xs").children(this.tabs.value.map((t) => ui.Button.new(`tab-${t.id}`).label(t.title).variant("ghost")))).child(deckhand.Surface.new("term", { kind: "terminal" }))"#,
    );
    let inspector = panel(
        "this.jobs = watch((s) => s.jobs.items ?? []);",
        r#"ui.Panel.new().child(text(this.jobs.value[0]?.progress)).children(this.jobs.value.map((j) => ui.Card.new().child(ui.Text.new(j.name).weight("semibold")).child(ui.KeyValueRow.new("Progress", `${j.progress}%`)).child(ui.Badge.new(j.state).tone("info"))))"#,
    );
    let status = panel(
        "this.unread = watch((s) => s.jobs.unread); this.usage = watch((s) => s.usage?.total);",
        r#"ui.Row.new().inset("md", "xs").spacing("md").child(ui.Text.new(`${this.unread.value} unread`).size("sm").ink("muted")).child(ui.Text.new(`${this.usage.value} tokens`).size("sm").mono())"#,
    );
    let panels = [("sidebar", "sidebar", sidebar), ("work", "work", work), ("inspector", "inspector", inspector), ("status", "status_bar", status)];
    panels.into_iter().flat_map(|(name, slot, main)| in_slot(name, slot, &main.replace("; }\n}", &format!("{DRAWN}; }}\n}}")))).collect()
}

fn moved(tick: usize) -> Value {
    let jobs: Vec<Value> = (0..6).map(|i| json!({ "id": i, "name": format!("Job {i}"), "progress": (tick + i) % 101, "state": "running" })).collect();
    let mut open = sessions(tick);
    // the title of a terminal follows what runs in it
    open[1]["tabs"][0]["title"] = json!(format!("claude {tick}"));
    json!({ "sessions": { "open": open, "current": 1, "count": 40 }, "jobs": { "unread": tick % 7, "items": jobs }, "usage": { "total": tick * 1000 } })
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
    let mut first = moved(0);
    first["desk"] = json!({ "left_open": true, "right_open": true });
    rig.full(first);
    assert_eq!(rig.problems(), json!({}));

    let mut ticks = 1..;
    let mut round = |rig: &mut Rig, count: usize| -> Vec<Frame> { ticks.by_ref().take(count).map(|tick| change(rig, tick)).collect() };
    round(&mut rig, WARM_UP);
    let drawn_before = PANELS.map(|name| drawn(&mut rig, name));
    // an unoptimized build says nothing about the shipped one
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

/// The processor time of this thread.
fn ran() -> Duration {
    #[cfg(unix)]
    return rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime).try_into().unwrap();
    #[cfg(not(unix))]
    std::time::UNIX_EPOCH.elapsed().unwrap()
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
    let text = json!({ "v": 1, "type": "view.delta", "rev": tick + 1, "views": moved(tick) }).to_string();
    let shell = rig.shell.clone();
    let (started, cpu) = (Instant::now(), ran());
    // GPUI's test build draws a changed window before `update_window` returns: the message is timed
    // inside it, and the scripts of that draw by the runtime
    let (told, before) = rig
        .cx
        .update_window(rig.window, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                let before = shell.script_time();
                shell.view_message(false, &text, cx).unwrap();
                shell.flush(window, cx);
                (started.elapsed(), before)
            })
        })
        .unwrap();
    let (whole, ran) = (started.elapsed(), ran() - cpu);
    let after = rig.cx.update(|cx| shell.read(cx).script_time());
    assert!(after > before, "the change was drawn in the time that was taken");
    debug_assert!(rig.tree("inspector").contains(&format!("\"{}\"", tick % 101)), "every panel followed");
    Frame { scripts: told + (after - before), whole, ran }
}
