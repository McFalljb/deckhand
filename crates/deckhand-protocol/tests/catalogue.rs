//! The catalogue is what the commands are, and a mistake in it is found.

use std::collections::BTreeSet;

use deckhand_protocol::{
    catalogue::tools::{DEFINITIONS_BYTES_MAX, Harness, Profile, TOOLS_MAX, Tool},
    r#gen::catalogue::{definition, problems},
};

#[test]
fn the_catalogue_agrees_with_the_commands() {
    let found = problems();
    assert!(found.is_empty(), "{} problems:\n{}", found.len(), found.join("\n"));
}

#[test]
fn every_profile_keeps_its_budget() {
    let mut most = (0, 0);
    for profile in Profile::all() {
        let tools = profile.tools();
        let bytes: usize = tools.iter().map(|tool| definition(*tool).to_string().len()).sum();
        println!("{profile:?}: {} tools, {bytes} bytes", tools.len());
        most = (most.0.max(tools.len()), most.1.max(bytes));
    }
    assert!(most.0 <= TOOLS_MAX && most.1 <= DEFINITIONS_BYTES_MAX, "{most:?}");
    let pi: BTreeSet<_> = Profile { harness: Harness::Pi, shell: true }.tools().into_iter().map(Tool::name).collect();
    let nine = ["agent_reply", "agent_send", "agent_start", "agent_status", "agent_stop", "app_screenshot", "ask_user", "browser_screenshot", "wait"];
    assert_eq!(pi, nine.into_iter().chain(["bg_shell", "bg_control", "workflow"]).map(String::from).collect());
}
