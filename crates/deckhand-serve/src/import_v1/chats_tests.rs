use deckhand_files::transcript::Harness;
use proptest::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::chats::{Chat, meant, turns};

const FOUR: [Harness; 4] = [Harness::Claude, Harness::Codex, Harness::Copilot, Harness::Pi];

/// The lines with which a harness writes down what an agent said: Codex writes two.
fn said(harness: Harness, text: &str) -> Vec<Value> {
    const TIME: &str = "2026-12-01T10:00:00Z";
    match harness {
        Harness::Claude => vec![json!({"type": "assistant", "timestamp": TIME, "message": {"role": "assistant", "content": text}})],
        Harness::Codex => vec![
            json!({"type": "response_item", "timestamp": TIME, "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]}}),
            json!({"type": "event_msg", "timestamp": TIME, "payload": {"type": "agent_message", "message": text}}),
        ],
        Harness::Copilot => vec![json!({"type": "assistant.message", "timestamp": TIME, "data": {"content": text}})],
        Harness::Pi | Harness::Antigravity => vec![json!({"type": "message", "timestamp": TIME, "message": {"role": "assistant", "content": text}})],
    }
}
fn counted(harness: Harness, lines: &[String]) -> Vec<u32> {
    turns(harness, None, lines.iter().map(String::as_bytes))
}

/// What is wrong with a line, so that v1 passed over it, or only nearly.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Line {
    Plain,
    Longest,
    TooLong,
    Deepest,
    TooDeep,
    Indented,
}
const LINES: [Line; 6] = [Line::Plain, Line::Longest, Line::TooLong, Line::Deepest, Line::TooDeep, Line::Indented];
impl Line {
    fn was_read(self) -> bool {
        matches!(self, Self::Plain | Self::Longest | Self::Deepest)
    }
    fn write(self, mut line: Value) -> String {
        let deep = |n: usize| (0..n).fold(json!(1), |inner, _| json!([inner]));
        match self {
            Self::Plain => {}
            Self::Longest | Self::TooLong => {
                line["more"] = json!("");
                let room = 64 * 1024 - line.to_string().len();
                line["more"] = json!("x".repeat(room + usize::from(self == Self::TooLong)));
            }
            Self::Deepest => line["more"] = deep(63),
            Self::TooDeep => line["more"] = deep(64),
            Self::Indented => return format!(" {line}"),
        }
        line.to_string()
    }
}

/// So many cases by day. A long test says more with `PROPTEST_CASES`.
fn by_day(few: u32) -> u32 {
    match ProptestConfig::default().cases {
        256 => few,
        many => many,
    }
}
#[test]
#[ignore = "the same for long: many more chats"]
fn each_at_length() {
    let done = std::process::Command::new(std::env::current_exe().unwrap()).arg("import_v1::chats_tests::a_turn").env("PROPTEST_CASES", "2000").status().unwrap();
    assert!(done.success(), "{done}");
}
proptest! {
    #![proptest_config(ProptestConfig { cases: by_day(50), ..ProptestConfig::default() })]
    /// v1's turn `n` is the `n`th that it read, and has the number now that it has among all that was said.
    #[test]
    fn a_turn_is_the_one_that_v1_meant(
        harness in prop::sample::select(FOUR.to_vec()),
        all in prop::collection::vec([prop::sample::select(LINES.to_vec()), prop::sample::select(LINES.to_vec())], 0..12),
        // (a longest line is too long with this one more)
        returns in any::<bool>(),
    ) {
        let (mut lines, mut expected) = (vec![], vec![]);
        for (turn, hows) in (1..).zip(&all) {
            let its = said(harness, &format!("turn {turn}"));
            if its.iter().zip(hows).any(|(_, how)| how.was_read() && !(returns && *how == Line::Longest)) {
                expected.push(turn);
            }
            lines.extend(its.into_iter().zip(hows).map(|(line, how)| how.write(line) + if returns { "\r" } else { "" }));
            // (something else, and no turn)
            lines.push("{}".into());
        }
        prop_assert_eq!(counted(harness, &lines), expected);
    }
}

/// The first 16 digits of its SHA-256.
fn digits(text: &str) -> String {
    Sha256::digest(text)[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}
fn chat(path: &str, conversation: &str) -> Chat {
    Chat { path: path.into(), conversation: format!("conv_{conversation}").parse().unwrap() }
}
/// What a source is now, if v1's turns 1 to 4 are these.
fn now(source: &str, chats: &[Chat]) -> Option<String> {
    meant(source, chats, |_| Some(vec![1, 3, 4, 9])).map(|it| it.to_string())
}

/// `sess_77c55bf5bd7042ab`: the first 16 digits of the SHA-256 of `/pi/one.jsonl`.
#[test]
fn a_source_names_a_chat_and_its_turns_or_stays_as_it_is() {
    for chats in [
        vec![chat("/pi/two.jsonl", "two"), chat("/pi/one.jsonl", "one")],
        vec![chat("/pi/one.jsonl.zst", "one"), chat("/pi/two.jsonl", "two")],
        vec![chat("/pi/one.jsonl", "one"), chat("/pi/one.jsonl.ZST", "one")],
    ] {
        for (cited, is) in [("", ""), ("#1", "#1-1"), ("#2", "#3-3"), ("#4@0a1b2c", ""), ("#5@0a1b2c", ""), ("#2-3", "#3-4"), ("#1-4", "#1-9"), ("#3-3", "#4-4")] {
            assert_eq!(now(&format!("sess_77c55bf5bd7042ab{cited}"), &chats), Some(format!("conv_one{is}")), "{cited}");
        }
        for cited in ["#", "#0", "#01", "#5", "#4-5", "#3-2", "#+1", "#-1", "#1-", "#1-2-3", "#1@", "#1@0A1B2C", "#1@0a1b2", "#0@0a1b2c", "#1-2@0a1b2c", "#99999999999999999999999", "#1#2"] {
            assert_eq!(now(&format!("sess_77c55bf5bd7042ab{cited}"), &chats), None, "{cited}");
        }
        for other in ["77c55bf5bd7042ab", "conv_one", "sess_", "sess_77c55bf5bd7042a", "sess_77C55BF5BD7042AB", "sess_0123456789abcdef", "session_77c55bf5bd7042ab", ""] {
            assert_eq!(now(other, &chats), None, "{other}");
        }
    }
}

#[test]
fn nobody_guesses_which_of_two_chats_is_meant() {
    let one = chat("/pi/one.jsonl", "one");
    // the old name is two chats', and the new one is
    for other in [chat("/pi/one.jsonl.zst", "other"), chat("/account/one.jsonl", "one")] {
        for chats in [[one.clone(), other.clone()], [other, one.clone()]] {
            assert_eq!(now("sess_77c55bf5bd7042ab", &chats), None, "{chats:?}");
            assert_eq!(now("sess_77c55bf5bd7042ab#1", &chats), None, "{chats:?}");
        }
    }
    // and nobody can read it
    assert_eq!(meant("sess_77c55bf5bd7042ab#1", &[one], |_| None), None);
}

/// But to the chat, which is the right one still.
#[test]
fn a_hash_of_words_that_are_gone_is_not_a_reference_to_new_words() {
    let [old, new] = ["Assistant: before", "Assistant: after"].map(digits);
    assert_ne!(&old[..6], &new[..6]);
    let source = format!("sess_77c55bf5bd7042ab#1@{}", &old[..6]);
    let chats = [chat("/pi/one.jsonl", "one")];
    let lines = said(Harness::Pi, "after").into_iter().map(|line| line.to_string()).collect::<Vec<_>>();
    assert_eq!(meant(&source, &chats, |_| Some(counted(Harness::Pi, &lines))).map(|it| it.to_string()), Some("conv_one".into()));
}

#[test]
fn the_old_reader_checks_bytes_before_trimming_or_repairing_them() {
    for harness in FOUR {
        let first = said(harness, "first").remove(0);
        let next = said(harness, "next").remove(0).to_string();
        let mut cr = Line::Longest.write(first).into_bytes();
        assert_eq!(cr.len(), 64 * 1024);
        cr.push(b'\r');
        let mut broken = said(harness, "!").remove(0).to_string().into_bytes();
        let at = broken.iter().position(|b| *b == b'!').unwrap();
        broken[at] = 0xff;
        for skipped in [&cr, &broken] {
            assert_eq!(turns(harness, None, [skipped.as_slice(), next.as_bytes()]), vec![2], "{harness:?}");
        }
    }
}

#[test]
fn a_line_too_long_for_both_readers_moves_neither_count() {
    let mut huge = said(Harness::Pi, "picture").remove(0).to_string().into_bytes();
    huge.resize(16 << 20, b' ');
    let next = said(Harness::Pi, "next").remove(0).to_string();
    assert_eq!(turns(Harness::Pi, None, [huge.as_slice(), next.as_bytes()]), vec![1]);
}

#[test]
fn a_plain_rollout_that_has_grown_wins_in_either_order() {
    let path = "/codex/sessions/rollout-one.jsonl";
    let source = format!("sess_{}#2", digits(path));
    let plain = chat(path, "one");
    let packed = chat(&format!("{path}.zst"), "one");
    for chats in [[packed.clone(), plain.clone()], [plain, packed]] {
        let found = meant(&source, &chats, |file| Some(if file.path.ends_with(".zst") { vec![1] } else { vec![1, 3] }));
        assert_eq!(found.map(|r| r.to_string()), Some("conv_one#3-3".into()));
    }
}
