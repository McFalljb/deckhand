//! `idle MS`: the promise that an idle window draws nothing. It ends once nothing asked for a frame for
//! that long, and fails when no such pause came within [`IDLE_WAIT`].
//!
//! A scene's window is out of sight, where macOS gives it no frames and the script draws it all the time.
//! So nothing draws it here, and what is counted is what GPUI would draw a window in sight for: something
//! in it changed, or wants to be called at the next frame. (What the renderer animates by itself GPUI does
//! not say.)

use super::*;

const IDLE_WAIT: Duration = Duration::from_secs(20);

pub struct Idle {
    until: Instant,
    /// since when nothing asked
    since: Instant,
    longest: Duration,
    frames: u32,
    /// as it was left at the last look
    left: Demand,
}

/// How the window stands with GPUI.
#[derive(Clone, Copy)]
struct Demand {
    dirty: bool,
    /// how much waits for its next frame: nothing takes those of a window out of sight
    callbacks: u64,
    /// the frames its app has shown: not those in which only a view in it is new
    frames: u64,
}

impl Desk<'_> {
    fn demand(&self) -> Demand {
        let state = self.cx.debug_state();
        let id = self.window.window_id().as_u64();
        let window = state["windows"].as_array().into_iter().flatten().find(|window| window["id"] == id).expect("GPUI has the window");
        let dirty = window["frame"]["dirty"].as_bool().expect("GPUI says how a window stands");
        let callbacks = window["frame"]["next_frame_callbacks"].as_u64().expect("and what waits for a frame");
        Demand { dirty, callbacks, frames: self.frames_drawn() }
    }

    pub(super) fn idle(&mut self, pause: Duration) -> HostStep {
        let (now, at) = (self.now(), self.demand());
        let started = self.app.update(self.cx, |app, _| app.script.idle.take());
        let first = started.is_none();
        let mut idle = started.unwrap_or(Idle { until: now + IDLE_WAIT, since: now, longest: Duration::ZERO, frames: 0, left: at });
        // it is to be drawn, or GPUI drew it by itself since
        if at.dirty || at.frames != idle.left.frames {
            idle.longest = idle.longest.max(now - idle.since);
            idle.since = now;
            idle.frames += 1;
        }
        if first || at.dirty {
            self.in_window(|window, cx| window.draw(cx).clear(cx));
            if self.demand().callbacks > at.callbacks {
                self.in_window(|window, _| window.refresh()); // that frame wants the next one: it is moving
            }
        }
        idle.left = self.demand();
        if now - idle.since >= pause {
            return HostStep::Held;
        }
        if now >= idle.until {
            return HostStep::Failed(format!("idle: the window was drawn {} times in {IDLE_WAIT:?}, and never left alone for longer than {:?}", idle.frames, idle.longest));
        }
        self.app.update(self.cx, |app, _| app.script.idle = Some(idle));
        HostStep::Again
    }
}
