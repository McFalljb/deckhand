//! Children of every kind: what they are given, what is heard of them, and their ends.

use deckhand_holder_wire::launch::Role;
use deckhand_holder_wire::message::{Needs, ToHolder, Whom};

use crate::core::{Core, News, key};
use crate::rig::{Rig, SIZE, agent, shell};

pub const TESTS: &[(&str, fn())] = &[("a_terminal_from_start_to_end", a_terminal_from_start_to_end), ("a_stdio_child_from_start_to_end", a_stdio_child_from_start_to_end)];

fn a_terminal_from_start_to_end() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    core.start(&mut rig, 1, shell(Role::Terminal(SIZE), "stty size; read x; echo \"got $x\"; read x; stty size; exit 7"));
    core.until_text(1, "30 90");
    core.input(1, b"hello\n");
    core.until_text(1, "got hello");
    assert!(core.front(1).own);
    core.say(&ToHolder::Resize { key: key(1), size: deckhand_holder_wire::launch::Size { columns: 100, rows: 40, width: 0, height: 0 } });
    core.input(1, b"\n");
    core.until_text(1, "40 100");
    assert_eq!(core.until_exit(1), (Some(7), None));
    let _ = (Needs::InFront, Whom::Group, News::Pong(0));
}

fn a_stdio_child_from_start_to_end() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    core.start(&mut rig, 1, agent(Role::Stdio, &["echo"]));
    core.input(1, b"a\nb\n");
    core.until_text(1, "1 b");
    core.close_input(1);
    assert_eq!(core.until_exit(1), (Some(0), None));
    assert_eq!(core.kids[&1].text(), "ready\n0 a\n1 b\nthe end\n");
}
