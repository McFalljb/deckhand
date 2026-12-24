//! What an agent is doing follows from what was reported. Nobody sets it.
use deckhand_protocol::activity::{Activity, ActivityState};

fn show(activity: &mut Activity) {
    activity.facts.turn = false;
    activity.recent.clear();
    activity.state = |_| ActivityState::Idle;
}

fn main() {}
