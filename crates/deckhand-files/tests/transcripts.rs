//! What the agents write: the lines of a file within bounds, and what a line of each agent means.

use deckhand_files::transcript::{Call, Limits, Line, Lines, LinesError, Object, Outcome, Place, Usage, claude, codex, copilot, parse, pi};
use proptest::prelude::*;
use std::{
    fs::{self, File},
    io::{Cursor, Read, Seek, SeekFrom, Write},
    path::Path,
};

const ALL: Limits = Limits { read: 1 << 20, text: 1 << 20, line: 64 * 1024 };

/// A line as a test compares it: where it starts, its text, and what is up with it.
type Seen = (u64, String, &'static str);

fn all<R: Read>(lines: &mut Lines<R>) -> (Vec<Seen>, Option<LinesError>) {
    let mut seen = Vec::new();
    loop {
        match lines.next() {
            Ok(Some(Line::Whole { start, text, is_finished })) => seen.push((start, String::from_utf8_lossy(text).into(), if is_finished { "" } else { "unfinished" })),
            Ok(Some(Line::TooLong { start, head })) => seen.push((start, String::from_utf8_lossy(head).into(), "too long")),
            Ok(None) => return (seen, None),
            Err(error) => return (seen, Some(error)),
        }
    }
}

fn seen(items: &[(u64, &str, &'static str)]) -> Vec<Seen> {
    items.iter().map(|(start, text, state)| (*start, (*text).to_owned(), *state)).collect()
}

#[test]
fn lines_come_with_their_places_and_their_bounds() {
    let text = "one\r\n\r\n\nlonger line\nfits\r\nrest";
    let mut lines = Lines::plain(text.as_bytes(), 0, Limits { line: 4, ..ALL });
    let wanted = [(0, "one", ""), (8, "long", "too long"), (20, "fits", ""), (26, "rest", "unfinished")];
    assert_eq!(all(&mut lines).0, seen(&wanted));
    assert_eq!((lines.is_cut(), lines.bytes_read()), (false, 30));
    // from the middle of a line: the first one is its rest
    assert_eq!(all(&mut Lines::plain(&text.as_bytes()[10..], 10, ALL)).0[0], (10, "nger line".into(), ""));
}

#[test]
fn a_limit_cuts_between_lines_and_never_within_one() {
    let text = "one\ntwo\nthree";
    for limit in 0..=text.len() as u64 + 1 {
        // nobody looks at the byte after the last one that may be read of the file
        for (limits, ends) in [(Limits { read: limit, ..ALL }, limit > 13), (Limits { text: limit, ..ALL }, limit >= 13)] {
            let mut file = Cursor::new(text);
            let mut lines = Lines::plain(&mut file, 0, limits);
            let count = all(&mut lines).0.len();
            let whole = text.as_bytes()[..13.min(limit as usize)].iter().filter(|byte| **byte == b'\n').count();
            assert_eq!((count, lines.is_cut()), (whole + usize::from(ends), !ends), "{limits:?}");
            let read = lines.bytes_read();
            assert!(read <= limits.read && file.position() == read, "{limits:?}: {read}");
        }
    }
}

/// A long chat is shown by its start and its end. (v1 counted the gap; here it is what neither of the two gave.)
#[test]
fn the_start_and_the_end_of_a_file_are_read_without_what_is_between() {
    let mut file = tempfile::tempfile().unwrap();
    (0..200).for_each(|n| writeln!(file, "{{\"idx\":{n:03},\"text\":\"{}\"}}", "x".repeat(20)).unwrap());
    let size = file.stream_position().unwrap();
    let limits = Limits { read: 256, ..ALL };
    let mut part = |start| {
        file.seek(SeekFrom::Start(start)).unwrap();
        let mut lines = Lines::plain(&file, start, limits);
        let found = all(&mut lines).0;
        (found, lines.bytes_read())
    };
    let (head, tail) = (part(0), part(size - 256));
    assert_eq!((head.1, tail.1), (256, 256));
    assert!(head.0[0].1.contains("\"idx\":000") && tail.0.last().unwrap().1.contains("\"idx\":199"));
    // the first one of the end is the rest of a line, and none is given twice
    assert!(parse(tail.0[0].1.as_bytes()).is_none() && tail.0[1..].iter().all(|line| parse(line.1.as_bytes()).is_some()));
    assert!(head.0.last().unwrap().0 < tail.0[0].0);
}

/// Who has gone before the first line costs no read at all.
#[test]
fn nothing_is_read_before_a_line_is_asked_for() {
    struct Never;
    impl Read for Never {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("nobody asked");
        }
    }
    assert_eq!(Lines::plain(Never, 0, ALL).bytes_read(), 0);
    #[cfg(feature = "zstd")]
    assert_eq!(Lines::zstd(Never, ALL).unwrap().bytes_read(), 0);
}

/// Reads on from `place` as far as `limits` go, and gives the lines that have an end.
fn read_on(path: &Path, place: Option<&Place>, limits: Limits) -> Option<(Vec<Seen>, Option<Place>)> {
    let file = File::open(path).unwrap();
    let mut lines = match place {
        Some(place) => Lines::go_on(&file, place, limits).unwrap()?,
        None => Lines::plain(&file, 0, limits),
    };
    let mut found = all(&mut lines).0;
    found.retain(|line| line.2 != "unfinished");
    Some((found, lines.place().unwrap()))
}

#[test]
fn a_file_that_was_written_again_is_not_read_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    let long = format!("{}\n", "x".repeat(9999));
    for before in ["one\n", &long, &format!("one\n{long}")] {
        let whole = format!("{before}partial");
        fs::write(&path, &whole).unwrap();
        let place = read_on(&path, None, ALL).unwrap().1.unwrap();
        assert_eq!(place.at, before.len() as u64);
        // it grew
        fs::File::options().append(true).open(&path).unwrap().write_all(b" line\nnext\n").unwrap();
        let (found, next) = read_on(&path, Some(&place), ALL).unwrap();
        assert_eq!(found, seen(&[(place.at, "partial line", ""), (place.at + 13, "next", "")]));
        assert_eq!(next.unwrap().at, place.at + 18);
        // it was cut, or cut and written again up to there and beyond, at its start or at its end
        let changed = |at: usize| {
            let mut text = whole.clone().into_bytes();
            text[at] ^= 1;
            String::from_utf8(text).unwrap() + "\nmore\n"
        };
        for text in ["".to_owned(), before[..before.len() - 1].to_owned(), "new\nlast record\n".to_owned() + &long, changed(0), changed(before.len() - 2), changed(before.len() - 1)] {
            fs::write(&path, text).unwrap();
            assert!(read_on(&path, Some(&place), ALL).is_none());
        }
        // or another file with the same text took its place
        fs::write(&path, &whole).unwrap();
        assert!(read_on(&path, Some(&place), ALL).is_some());
        fs::write(dir.path().join("b"), &whole).unwrap();
        fs::rename(dir.path().join("b"), &path).unwrap();
        assert!(read_on(&path, Some(&place), ALL).is_none());
    }
    fs::write(&path, "no end").unwrap();
    assert_eq!(read_on(&path, None, ALL).unwrap(), (vec![], None));
}

struct Failing;

impl Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::PermissionDenied.into())
    }
}

#[test]
fn a_file_that_fails_gives_its_lines_and_then_its_error() {
    let mut lines = Lines::plain("one\ntwo".as_bytes().chain(Failing), 0, ALL);
    let (found, error) = all(&mut lines);
    assert_eq!(found, seen(&[(0, "one", "")]));
    assert!(matches!(error, Some(LinesError::Io(error)) if error.kind() == std::io::ErrorKind::PermissionDenied));
    assert!(matches!(lines.next(), Ok(None)));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..Default::default() })]

    /// However a file is parted into reads, its lines are those of the whole text.
    #[test]
    fn lines_are_those_of_the_text(parts in prop::collection::vec("[ab]{0,6}(\r?\n){0,2}", 0..40), size in 1usize..9, most in 1usize..6) {
        struct Slow<'a>(&'a [u8], usize);
        impl Read for Slow<'_> {
            fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
                let n = self.1.min(into.len());
                self.0.read(&mut into[..n])
            }
        }
        let text = parts.concat();
        let mut at = 0;
        let mut wanted = Vec::new();
        for part in text.split_inclusive('\n') {
            let line = part.trim_end_matches(['\r', '\n']);
            if !line.is_empty() {
                let state = if line.len() > most { "too long" } else if part.ends_with('\n') { "" } else { "unfinished" };
                wanted.push((at, line[..line.len().min(most)].to_owned(), state));
            }
            at += part.len() as u64;
        }
        let mut lines = Lines::plain(Slow(text.as_bytes(), size), 0, Limits { line: most, ..ALL });
        prop_assert_eq!(all(&mut lines).0, wanted);
    }

    /// Reading on from where a limit cut it gives what reading in one go does.
    #[test]
    fn a_read_goes_on_where_a_limit_cut_it(text in "[ab\r\n]{0,40}", limit in 0u64..45, by_text in any::<bool>()) {
        let limits = if by_text { Limits { text: limit, ..ALL } } else { Limits { read: limit, ..ALL } };
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(file.path(), &text).unwrap();
        let (mut found, place) = read_on(file.path(), None, limits).unwrap();
        prop_assert_eq!(place.map_or(0, |place| place.at), text.as_bytes()[..text.len().min(limit as usize)].iter().rposition(|byte| *byte == b'\n').map_or(0, |end| end as u64 + 1));
        found.extend(read_on(file.path(), place.as_ref(), ALL).unwrap().0);
        prop_assert_eq!(found, read_on(file.path(), None, ALL).unwrap().0);
    }

    #[test]
    fn a_line_of_any_text_is_no_trouble(line in "(\\\\|u|d83d|\\\\ud83d|\\\\ude00|\"|\\{|\\}|:|é|a){0,16}") {
        parse(line.as_bytes());
        parse(format!("{{\"a\":\"{line}\"}}").as_bytes());
    }
}

#[cfg(feature = "zstd")]
mod compressed {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/../../tests/codex-zst/{name}.jsonl.zst", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn read(file: &[u8], limits: Limits) -> (Vec<Seen>, Option<LinesError>, bool) {
        let mut lines = Lines::zstd(file, limits).unwrap();
        let (seen, error) = all(&mut lines);
        assert!(lines.bytes_read() <= limits.read);
        (seen, error, lines.is_cut())
    }

    #[test]
    fn a_compressed_file_reads_like_a_plain_one() {
        let (lines, error, is_cut) = read(&fixture("good"), ALL);
        assert!(error.is_none() && !is_cut && lines.len() == 61);
        let first = parse(lines[0].1.as_bytes()).unwrap();
        assert!(matches!(codex::line(&first), codex::Line::Start(codex::Start { source: Some("cli"), is_helper: false, .. })));
        // the largest window that is allowed, a frame to pass over, and one after the other
        assert_eq!(read(&fixture("window-8m"), ALL).0.len(), 2);
        assert_eq!(read(&fixture("skippable-prefix"), ALL).0, lines);
        assert_eq!(read(&[fixture("good"), fixture("good")].concat(), ALL).0.len(), 122);
        assert!(matches!(read(&[], ALL), (lines, None, false) if lines.is_empty()));
    }

    #[test]
    fn a_damaged_file_is_named_and_what_was_good_is_kept() {
        // a window of the largest size that is read, and one of the next
        let with_window = |log| {
            let mut encoder = zstd::Encoder::new(Vec::new(), 1).unwrap();
            encoder.window_log(log).unwrap();
            encoder.write_all(b"one\n").unwrap();
            encoder.flush().unwrap();
            encoder.finish().unwrap()
        };
        assert!(matches!(read(&with_window(23), ALL), (lines, None, false) if lines.len() == 1));
        assert!(matches!(read(&with_window(24), ALL), (lines, Some(LinesError::Damaged), false) if lines.is_empty()));
        for name in ["huge-window", "garbage", "garbage-magic"] {
            assert!(matches!(read(&fixture(name), ALL), (lines, Some(LinesError::Damaged), false) if lines.is_empty()), "{name}");
        }
        assert!(matches!(read(&fixture("truncated"), ALL).1, Some(LinesError::CutOff)));
        let good = fixture("good");
        let (lines, error, _) = read(&good[..good.len() - 100], ALL);
        assert!(!lines.is_empty() && lines.iter().all(|line| line.2.is_empty()) && matches!(error, Some(LinesError::CutOff)));
    }

    #[test]
    fn what_a_small_file_unpacks_to_is_bounded() {
        let (lines, error, is_cut) = read(&fixture("good"), Limits { text: 60_000, ..ALL });
        assert!(error.is_none() && is_cut && (1..61).contains(&lines.len()));
        // no line within the bounds: of the text, of the line and of the file itself
        assert!(matches!(read(&fixture("long-line"), Limits { text: 256 * 1024, ..ALL }), (lines, None, true) if lines.is_empty()));
        assert!(matches!(&*read(&fixture("line-over-64k"), ALL).0, [(0, head, "too long")] if head.len() == ALL.line));
        assert!(matches!(read(&fixture("skippable-prefix"), Limits { read: 256 * 1024, ..ALL }), (lines, None, true) if lines.is_empty()));
        let bomb = zstd::encode_all(&vec![b'a'; 64 << 20][..], 3).unwrap();
        assert!(bomb.len() < 64 * 1024);
        assert!(matches!(&read(&bomb, ALL), (lines, None, true) if lines.is_empty()));
    }
}

fn object(json: &str) -> Object {
    parse(json.as_bytes()).unwrap()
}

#[test]
fn half_an_emoji_costs_a_character_and_not_the_line() {
    let read = |json: &str| object(json)["a"].as_str().unwrap().to_owned();
    assert_eq!(read(r#"{"a":"x\ud83d"}"#), "x\u{fffd}");
    assert_eq!(read(r#"{"a":"\ude00\ud83d\ude00\\ud83d\ud83d\n"}"#), "\u{fffd}😀\\ud83d\u{fffd}\n");
    assert_eq!(read(r#"{"a":"\ud83d\ud83d\ude00\ud83dx"}"#), "\u{fffd}😀\u{fffd}x");
    assert_eq!(parse(b"{\"a\":\"\xff\"}").unwrap()["a"], "\u{fffd}");
    for text in ["", "[]", "1", "{", "{\"a\":\"\\u12\"}"] {
        assert!(parse(text.as_bytes()).is_none(), "{text}");
    }
}

fn origin(lines: &[&str]) -> (Option<bool>, Vec<bool>) {
    let mut origin = claude::Origin::default();
    let kept = lines.iter().map(|line| origin.see(&object(line))).collect();
    (origin.is_a_persons(), kept)
}

#[test]
fn a_claude_chat_is_a_persons_unless_its_first_lines_say_otherwise() {
    let own = r#"{"type":"user","isSidechain":false,"entrypoint":"cli"}"#;
    let sdk = r#"{"type":"user","entrypoint":"sdk-ts","userType":"external"}"#;
    let bare = r#"{"type":"assistant"}"#;
    let helper = r#"{"type":"user","isSidechain":true}"#;
    let attachment = r#"{"type":"attachment","entrypoint":"sdk-ts"}"#;
    let meta = r#"{"type":"user","isMeta":true,"entrypoint":"sdk-ts"}"#;
    let cases = [
        (vec![], Some(true)),
        (vec![own], Some(true)),
        // (a person can still go on with it)
        (vec![sdk], None),
        (vec![sdk, bare], None),
        // a person's, whatever comes later
        (vec![own, attachment, sdk], Some(true)),
        (vec![attachment, meta, own], Some(true)),
        (vec![attachment, meta], Some(true)),
        (vec![bare, sdk], Some(true)),
        (vec![sdk, own], Some(true)),
        (vec![helper], Some(false)),
    ];
    for (lines, is_a_persons) in cases {
        assert_eq!(origin(&lines).0, is_a_persons, "{lines:?}");
    }
    // a helper's line within a person's chat
    assert_eq!(origin(&[own, helper]), (Some(true), vec![true, false]));
}

#[test]
fn claude_lines_are_read() {
    let line = object(
        r#"{"type":"assistant","isSidechain":false,"costUSD":0.1,"isApiErrorMessage":true,"error":"rate_limit","message":{"id":"m1","model":"opus","role":"assistant","stop_reason":"end_turn","content":[
            {"type":"thinking","thinking":"..."},{"type":"text","text":" Done"},{"type":"text","text":""},{"type":"text","text":"Really "},{"type":"tool_use","id":"t1","name":"Read","input":{"path":"a"}}],
            "usage":{"input_tokens":5,"output_tokens":7.0,"cache_read_input_tokens":3,"cache_creation_input_tokens":-2}}}"#,
    );
    let claude::Line::Message(message) = claude::line(&line) else { panic!() };
    assert_eq!((message.is_user, message.is_turn, message.id, message.model, message.stop_reason), (false, true, Some("m1"), Some("opus"), Some("end_turn")));
    assert_eq!((message.is_api_error, message.error, message.has_thinking), (true, Some("rate_limit"), true));
    assert_eq!((message.text(), message.texts().next()), ("Done\nReally".into(), Some(" Done")));
    assert_eq!(message.calls().collect::<Vec<_>>(), [Call { id: "t1", name: "Read", arguments: Some(&serde_json::json!({ "path": "a" })) }]);
    assert_eq!(message.usage, Some(Usage { input: Some(5), output: Some(7), cache_read: Some(3), cache_write: Some(0), cost: 0.1 }));

    let line = object(
        r#"{"type":"user","message":{"role":"user","usage":{},"content":[
            {"type":"tool_result","tool_use_id":"t1","is_error":true,"content":[{"type":"text","text":"a"},{"text":""},{"text":"b"}]},{"type":"tool_result","tool_use_id":"t2","content":"c"}]}}"#,
    );
    let claude::Line::Message(message) = claude::line(&line) else { panic!() };
    let outcomes: Vec<_> = message.outcomes().collect();
    assert_eq!(outcomes, [Outcome { id: "t1", is_error: Some(true), text: "a\n\nb".into() }, Outcome { id: "t2", is_error: None, text: "c".into() }]);
    assert_eq!((message.is_user, message.is_turn, message.usage), (true, true, None));

    // what isn't said counts for its usage, and none of its content is given: a kind that isn't known, and Claude's own
    let content =
        r#""message":{"role":"assistant","content":[{"type":"thinking"},{"type":"text","text":"x"},{"type":"tool_use","id":"t"},{"type":"tool_result","content":"y"}],"usage":{"output_tokens":7}}"#;
    for kind in [r#""type":"newmeta""#, r#""type":"assistant","isMeta":true"#, r#""type":"assistant","isCompactSummary":true"#, r#""kind":1"#] {
        let line = object(&format!("{{{kind},{content}}}"));
        let claude::Line::Message(message) = claude::line(&line) else { panic!() };
        assert_eq!((message.is_turn, message.usage.unwrap().output, message.has_thinking), (false, Some(7), true), "{kind}");
        assert_eq!((message.text(), message.texts().count(), message.calls().count(), message.outcomes().count()), (String::new(), 0, 0, 0), "{kind}");
    }

    assert_eq!(claude::line(&object(r#"{"type":"custom-title","customTitle":"T"}"#)), claude::Line::OwnTitle("T"));
    assert_eq!(claude::line(&object(r#"{"type":"ai-title","aiTitle":"T"}"#)), claude::Line::Title("T"));
    assert_eq!(claude::line(&object(r#"{"type":"summary","summary":"S"}"#)), claude::Line::Summary("S"));
    assert_eq!(claude::line(&object(r#"{"type":"system","subtype":"compact_boundary"}"#)), claude::Line::Compacted);
    for other in ["{}", r#"{"type":"system"}"#, r#"{"type":"user","message":{"role":"tool"}}"#, r#"{"type":"user","message":"x"}"#, r#"{"type":"summary","summary":1}"#] {
        assert_eq!(claude::line(&object(other)), claude::Line::Other, "{other}");
    }
}

#[test]
fn codex_lines_are_read() {
    let start = |json: &str| match codex::line(&object(json)) {
        codex::Line::Start(start) => (start.id.map(str::to_owned), start.source.map(str::to_owned), start.is_helper),
        other => panic!("{other:?}"),
    };
    assert_eq!(start(r#"{"type":"session_meta","payload":{"id":"1","source":{"subagent":"worker"}}}"#), (Some("1".into()), None, true));
    assert_eq!(start(r#"{"type":"session_meta","payload":{"source":"cli"}}"#), (None, Some("cli".into()), false));
    assert_eq!(start(r#"{"type":"session_meta","payload":{}}"#), (None, None, false));

    let cases = [
        (r#"{"type":"turn_context","payload":{"model":"m"}}"#, codex::Line::Model("m")),
        (
            r#"{"type":"response_item","payload":{"type":"message","role":"user","model":"m","content":[{"type":"input_text","text":" a"},{"type":"image","text":"no"},{"type":"text","text":"b "}]}}"#,
            codex::Line::Message(codex::Message { is_user: true, text: "a\nb".into(), model: Some("m"), is_shown: false }),
        ),
        (r#"{"type":"event_msg","payload":{"type":"agent_message","message":" a "}}"#, codex::Line::Message(codex::Message { is_user: false, text: "a".into(), model: None, is_shown: true })),
        (r#"{"type":"response_item","payload":{"type":"message","role":"developer","content":"x"}}"#, codex::Line::Other),
        (
            r#"{"type":"response_item","payload":{"type":"custom_tool_call","call_id":"c","name":"n","arguments":null,"input":"i"}}"#,
            codex::Line::Call(Call { id: "c", name: "n", arguments: Some(&"i".into()) }),
        ),
        (r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"c","output":"o"}}"#, codex::Line::Outcome(Outcome { id: "c", is_error: None, text: "o".into() })),
        (
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":12,"output_tokens":34,"cached_input_tokens":56}}}}"#,
            codex::Line::Tokens(Some(Usage { input: Some(12), output: Some(34), cache_read: Some(56), ..Usage::default() })),
        ),
        (r#"{"type":"event_msg","payload":{"type":"token_count","info":null}}"#, codex::Line::Tokens(None)),
        (r#"{"type":"event_msg","payload":{"type":"turn_aborted"}}"#, codex::Line::Aborted),
        (r#"{"type":"event_msg"}"#, codex::Line::Other),
    ];
    for (json, wanted) in cases {
        assert_eq!(codex::line(&object(json)), wanted, "{json}");
    }
}

#[test]
fn a_codex_message_and_its_twin_are_one_turn() {
    let mut turns = codex::Turns::default();
    let mut is_new = |is_user, text: &str, is_shown| turns.is_new(&codex::Message { is_user, text: text.into(), model: None, is_shown });
    assert!(is_new(true, "hello", false));
    assert!(!is_new(true, "hello", true));
    // the user says it again, twice
    assert!(is_new(true, "hello", false));
    assert!(is_new(true, "hello", false));
    // the other one answers the same, and there the shown one is first
    assert!(is_new(false, "hello", true));
    assert!(!is_new(false, "hello", false));
    assert!(is_new(false, "hello", true) && is_new(false, "other", false));
}

#[test]
fn copilot_lines_are_read() {
    let start = copilot::Start { is_resumed: false, id: Some("s"), folder: Some("/b"), model: Some("m"), time: Some("t") };
    let cases = [
        (r#"{"type":"session.start","data":{"sessionId":" s ","context":{"cwd":"a"},"cwd":"/b","selectedModel":"m","startTime":"t"}}"#, copilot::Line::Start(start)),
        (r#"{"type":"session.resume","data":{"context":{"cwd":"/a"},"cwd":"/b"}}"#, copilot::Line::Start(copilot::Start { is_resumed: true, id: None, folder: Some("/a"), model: None, time: None })),
        (r#"{"type":"session.model_change","data":{"newModel":"m"}}"#, copilot::Line::Model("m")),
        (r#"{"type":"user.message","data":{"content":" hi "}}"#, copilot::Line::User("hi")),
        (r#"{"type":"assistant.message","data":{"model":"m","content":"  Top answer  ","parentToolCallId":""}}"#, copilot::Line::Answer { text: "Top answer", model: Some("m") }),
        (r#"{"type":"assistant.message","data":{"parentToolCallId":"call-9","content":"a helper's"}}"#, copilot::Line::Other),
        (r#"{"type":"tool.execution_start","data":{"toolCallId":"c","toolName":"","name":"n","arguments":1}}"#, copilot::Line::Call(Call { id: "c", name: "n", arguments: Some(&1.into()) })),
        (r#"{"type":"skill.invoked","data":{"name":"n","path":"/p"}}"#, copilot::Line::Skill { name: "n", path: Some("/p") }),
        (r#"{"type":"abort","data":{}}"#, copilot::Line::Aborted),
        (r#"{"type":"abort"}"#, copilot::Line::Other),
    ];
    for (json, wanted) in cases {
        assert_eq!(copilot::line(&object(json)), wanted, "{json}");
    }
    let outcomes = [
        (r#""success":true,"result":{"content":"r"}"#, Some(false), "r"),
        (r#""result":"r""#, None, "r"),
        (r#""success":true,"result":"r","error":{"message":"e"}"#, Some(true), "e"),
        (r#""result":"r","error":{}"#, Some(true), "r"),
        (r#""success":false,"error":"e""#, Some(true), "e"),
        (r#""success":false,"result":"r","error":"""#, Some(true), "r"),
    ];
    for (fields, is_error, text) in outcomes {
        let line = object(&format!(r#"{{"type":"tool.execution_complete","data":{{"toolCallId":"c",{fields}}}}}"#));
        assert_eq!(copilot::line(&line), copilot::Line::Outcome(Outcome { id: "c", is_error, text: text.into() }), "{fields}");
    }
}

#[test]
fn pi_lines_are_read() {
    let model = |json: &str| pi::header(&object(json)).unwrap().full_model();
    assert_eq!(model(r#"{"type":"session","provider":"anthropic","modelId":"m"}"#).unwrap(), "anthropic/m");
    assert_eq!(model(r#"{"type":"session","provider":"anthropic","modelId":"m","model":"x/y"}"#).unwrap(), "x/y");
    assert_eq!((model(r#"{"type":"session","modelId":"m"}"#), model(r#"{"type":"session","provider":"p"}"#)), (Some("m".into()), None));
    assert_eq!(pi::header(&object(r#"{"type":"message","id":"p1"}"#)), None);
    // an old Pi's first line, which is no header, still says where the chat was
    let old = object(r#"{"cwd":"/work/my-project"}"#);
    assert_eq!((pi::header(&old), pi::folder(&old)), (None, Some("/work/my-project")));
    assert_eq!((pi::folder(&object(r#"{"type":"session","cwd":"/w"}"#)), pi::folder(&object(r#"{"cwd":1}"#))), (Some("/w"), None));

    let line = object(
        r#"{"type":"message","message":{"role":"assistant","provider":"antigravity","model":"gemini-3","stopReason":"stop","timestamp":17,"content":[{"type":"text","text":"Hi"},
            {"type":"toolCall","id":"c1","name":"bash","arguments":{"cmd":"ls"}}],"usage":{"input":10,"output":5,"cacheRead":2,"cache_read_input_tokens":9,"cache_creation_input_tokens":4,
            "agyActual":{"input":100,"output":50,"cacheRead":"x"},"cost":{"total":0.25}}}}"#,
    );
    let pi::Line::Message(message) = pi::line(&line) else { panic!() };
    assert_eq!((message.is_user, message.provider, message.model, message.stop_reason, message.time), (false, Some("antigravity"), Some("gemini-3"), Some("stop"), Some(17_000)));
    assert_eq!((message.text(), message.calls().map(|call| call.name).collect::<Vec<_>>()), ("Hi".into(), vec!["bash"]));
    assert_eq!(message.usage, Some(Usage { input: Some(100), output: Some(50), cache_read: Some(2), cache_write: Some(4), cost: 0.25 }));

    let usage = Some(Usage { input: Some(1), ..Usage::default() });
    let data = object(r#"{"goal":1}"#);
    let outcome = |milliseconds| pi::Line::Outcome { tool: "bash", outcome: Outcome { id: "c", is_error: Some(false), text: "a\nb".into() }, time: None, milliseconds };
    let spaced = pi::Line::Outcome { tool: "bash", outcome: Outcome { id: "c", is_error: Some(false), text: "a\n\nb".into() }, time: None, milliseconds: None };
    let cases = [
        (r#"{"type":"session_info","name":"N"}"#, pi::Line::Name("N")),
        (r#"{"type":"model_change","provider":"p","modelId":"m"}"#, pi::Line::Model { provider: Some("p"), model: Some("m") }),
        (r#"{"type":"compaction","summary":"s","tokensBefore":9.0,"usage":{"input":1}}"#, pi::Line::Compacted { summary: Some("s"), tokens_before: 9, usage }),
        (r#"{"type":"branch_summary","usage":{"input":1}}"#, pi::Line::BranchSummary { usage }),
        (r#"{"type":"custom","customType":"pi-goal","data":{"goal":1}}"#, pi::Line::Custom { kind: "pi-goal", data: Some(&data) }),
        (
            r#"{"type":"message","message":{"role":"toolResult","toolName":"bash","toolCallId":"c","isError":false,"durationMs":-1,"details":{"durationMs":8},"content":[{"text":"a"},{"text":"b"}]}}"#,
            outcome(Some(8)),
        ),
        (r#"{"type":"message","message":{"role":"toolResult","toolName":"bash","toolCallId":"c","isError":false,"content":"a\nb"}}"#, outcome(None)),
        // an empty part between two is an empty line
        (r#"{"type":"message","message":{"role":"toolResult","toolName":"bash","toolCallId":"c","isError":false,"content":[{"text":""},{"text":"a"},{"text":""},{"text":"b"}]}}"#, spaced),
        // what the model was told isn't said by anybody, but it may name a helper's role
        (r#"{"type":"message","message":{"role":"developer","content":"x <active_agent name=\"Scout\"/>"}}"#, pi::Line::Instructions { role: Some("scout".into()) }),
        (r#"{"type":"message","message":{"role":"system","content":[{"type":"text","text":"x"},{"text":"<active_agent name='worker'/>"}]}}"#, pi::Line::Instructions { role: Some("worker".into()) }),
        (r#"{"type":"message","message":{"role":"system","content":"secret"}}"#, pi::Line::Instructions { role: None }),
        (r#"{"type":"message","message":{"role":"custom"}}"#, pi::Line::Other),
        ("{}", pi::Line::Other),
    ];
    for (json, wanted) in cases {
        assert_eq!(pi::line(&object(json)), wanted, "{json}");
    }
}

#[test]
fn a_helper_is_known_by_the_role_in_its_instructions() {
    let cases = [
        (r#"x <active_agent name="deckhand.worker"/> y"#, Some("deckhand.worker")),
        ("<active_agent name='Blender-Artist'>", Some("blender-artist")),
        (r#"<active_agent name="user"/> <active_agent id="1" name= "scout"/>"#, Some("scout")),
        (r#"<active_agent name="a/../b"/>"#, None),
        (r#"<active_agent name="unclosed/>"#, None),
        (r#"<active_agent name="a""#, None),
        ("<active_agent name=é>", None),
        ("", None),
    ];
    for (text, wanted) in cases {
        assert_eq!(pi::active_agent(text).as_deref(), wanted, "{text}");
    }
    assert_eq!((pi::role(" `Worker`: ").as_deref(), pi::role("a..b"), pi::role("-a"), pi::role(&"a".repeat(65))), (Some("worker"), None, None, None));
}
