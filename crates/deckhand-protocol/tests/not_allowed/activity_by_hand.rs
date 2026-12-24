//! What an agent is doing follows from what was reported. Nobody sets it.
use deckhand_protocol::activity::{Activity, ActivityState};

fn show(activity: &mut Activity) {
    activity.turn.is = false;
    activity.tasks.all.clear();
    activity.state = |_| ActivityState::Idle;
}

fn main() {}
