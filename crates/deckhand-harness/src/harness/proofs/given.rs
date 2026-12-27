//! What each harness's flags mean, what of them is refused, and what saved ones come to.

use super::{
    super::flags::{ANTIGRAVITY, CLAUDE, CODEX, COPILOT, PI, join, merged, never_asks, only_harmless, read, said, split, to_save, weakens, words},
    *,
};
use crate::limits::{FLAG_BYTES_MAX, FLAG_WORDS_MAX, FLAGS_BYTES_MAX};

fn facts(name: &'static str, flags: &'static Flags) -> Facts {
    Facts { name, flags, ..*scripted::NAMES.facts() }
}
fn all() -> [Facts; 5] {
    [facts("Pi", &PI), facts("Claude Code", &CLAUDE), facts("Codex", &CODEX), facts("Antigravity", &ANTIGRAVITY), facts("Copilot", &COPILOT)]
}
/// As a shell would have these words.
fn of(line: &str) -> Vec<String> {
    split(line).unwrap()
}
/// What a line comes to, in short: the model, how much it thinks, and each other flag with what it is.
fn is(facts: &Facts, line: &str) -> String {
    let it = match said(facts, None, None, &of(line)) {
        Err(why) => return format!("no: {}", why.message()),
        Ok(it) => it,
    };
    let mut all = vec![];
    all.extend(it.model.map(|it| format!("model {it}")));
    all.extend(it.thinking.map(|it| format!("thinks {it}")));
    all.extend(it.others.iter().map(|it| {
        format!(
            "{} {}",
            it.name().replace('`', ""),
            if it.weakens() {
                "weakens"
            } else if it.is_safe() {
                "safe"
            } else {
                "plain"
            }
        )
    }));
    all.join(", ")
}

/// Nothing is evaluated, and what is saved in one line is read back word by word.
#[test]
fn flags_are_words_and_never_a_shells_text() {
    assert_eq!(of(r#"--a '$HOME `x`' "$(rm) \"q\" \n" b\ c;d ~/e *"#), ["--a", "$HOME `x`", r#"$(rm) "q" \n"#, "b c;d", "~/e", "*"]);
    for open in ["--a 'b", "--a \"b", "--a b\\"] {
        assert_eq!(code(&split(open)), Some(ErrorCode::BadArguments), "{open}");
    }
    let signs = ["a", " ", "'", "\"", "\\", "$", "\t", "é"];
    for nth in 0..8 * 8 * 8 {
        let two = [[signs[nth % 8], signs[nth / 8 % 8], signs[nth / 64]].concat(), "-".into(), String::new()];
        assert_eq!(split(&join(&two)).unwrap(), two);
    }
}

#[test]
pub fn flags_can_be_so_many_and_so_long() {
    let pi = &all()[1];
    let fits = |words: &[String]| read(pi, words).map(|all| all.len());
    let many = |n: usize| vec!["--verbose".to_string(); n];
    assert_eq!((fits(&many(FLAG_WORDS_MAX)).unwrap(), code(&fits(&many(FLAG_WORDS_MAX + 1)))), (FLAG_WORDS_MAX, Some(ErrorCode::BadArguments)));
    let long = |bytes: usize| [format!("--x={}", "y".repeat(bytes - 4))];
    assert_eq!((fits(&long(FLAG_BYTES_MAX)).unwrap(), code(&fits(&long(FLAG_BYTES_MAX + 1)))), (1, Some(ErrorCode::BadArguments)));
    let mut four = vec![long(FLAG_BYTES_MAX)[0].clone(); FLAGS_BYTES_MAX / FLAG_BYTES_MAX];
    assert_eq!(fits(&four).unwrap(), 4);
    four.push("-x".into());
    assert_eq!(code(&fits(&four)), Some(ErrorCode::BadArguments));
    assert_eq!(code(&split(&" ".repeat(FLAGS_BYTES_MAX + 1))), Some(ErrorCode::BadArguments));
    for wrong in ["", "--x=a\nb", "--x=\0"] {
        assert_eq!(code(&fits(&[wrong.into()])), Some(ErrorCode::BadArguments));
    }
}

#[test]
fn each_harness_knows_what_a_flag_means() {
    let [pi, claude, codex, agy, copilot] = &all();
    let table: &[(&Facts, &str, &str)] = &[
        (pi, "--model demo:high --verbose", "model demo, thinks high, --verbose safe"),
        (pi, "--model openai/gpt:XHIGH", "model openai/gpt, thinks xhigh"),
        (pi, "--model local:7b", "model local:7b"),
        (pi, "--thinking high --model demo:low", "no: Say only once how much it thinks."),
        (pi, "--thinking much", "no: Pi thinks off, minimal, low, medium, high, xhigh."),
        (pi, "--model=demo", "no: `--model`: Write its value as a word of its own."),
        (pi, "--provider mine --offline", "--provider safe, --offline safe"),
        (pi, "--model --offline", "no: `--model`: It needs a value."),
        (pi, "--offline hello", "no: One word is no flag, and Pi would take it for a prompt or a command."),
        (pi, "@notes.md", "no: One word is no flag, and Pi would take it for a prompt or a command."),
        (pi, "--mode rpc", "no: `--mode`: It wouldn't run in a tab."),
        (pi, "--no-session", "no: `--no-session`: Deckhand says which conversation it is in."),
        (pi, "-c", "no: `--continue`: Deckhand says which conversation it is in."),
        (pi, "--session x", "no: `--session`: Deckhand says which conversation it is in."),
        (pi, "-e x", "no: `--extension`: Deckhand's own integration comes as an extension."),
        (pi, "--their-own", "no: Deckhand doesn't give Pi `--their-own`."),
        (pi, "install npm:x", "no: One word is no flag, and Pi would take it for a prompt or a command."),
        (claude, "--model=opus --effort max --verbose", "model opus, thinks max, --verbose safe"),
        (claude, "--model opus --model sonnet", "no: Say only once which model it has."),
        (claude, "--permission-mode plan", "--permission-mode plain"),
        (claude, "--permission-mode bypassPermissions", "--permission-mode weakens"),
        (claude, "--dangerously-skip-permissions", "--dangerously-skip-permissions weakens"),
        (claude, "--dangerously-skip-permissions=false", "--dangerously-skip-permissions plain"),
        (claude, "--allowedTools Bash Edit --verbose", "--allowedTools weakens, --verbose safe"),
        (claude, "--new-one with a value", "--new-one weakens"),
        (claude, "--allowedTools=Bash --add-dir=/a --verbose", "--allowedTools weakens, --add-dir weakens, --verbose safe"),
        (claude, "--add-dir=/a hello", "no: One word is no flag, and Claude Code would take it for a prompt or a command."),
        (claude, "--new-one=1 hello", "no: One word is no flag, and Claude Code would take it for a prompt or a command."),
        (claude, "-r x", "no: `--resume`: Deckhand says which conversation it is in."),
        (claude, "--session-id x", "no: Deckhand gives Claude Code its `--session-id` itself."),
        (claude, "-dp", "no: Write each flag by itself."),
        (codex, "-m gpt -c model_reasoning_effort=high", "model gpt, thinks high"),
        (codex, r#"-c 'model = "gpt"' --strict-config"#, "model gpt, --strict-config safe"),
        (codex, r#"-c '"model"="gpt"'"#, "model gpt"),
        (codex, "-m gpt -c model=other", "no: Say only once which model it has."),
        (codex, "-s read-only", "--sandbox plain"),
        (codex, "-sdanger-full-access", "--sandbox weakens"),
        (codex, r#"-c sandbox_mode='"danger-full-access"'"#, "--sandbox weakens"),
        (codex, "-a never", "--ask-for-approval weakens"),
        (codex, "-c approval_policy=on-request", "--ask-for-approval plain"),
        (codex, "-c approval_policy.granular.x=true", "--ask-for-approval weakens"),
        (codex, "-c who_knows=1", "--config weakens"),
        (codex, "-c hooks.Stop=x", "no: `--config`: Deckhand's own hooks are there."),
        (codex, r#"-c 'mcp_servers."deckhand".url=x'"#, "no: `--config`: Those are Deckhand's own tools."),
        (codex, "-c mcp_servers.other.url=x", "--config weakens"),
        (codex, "-c profile=x", "no: `--config`: Choose a profile with `--profile`."),
        (codex, "-C /elsewhere", "no: `--cd`: It works in the folder of its tab."),
        (agy, "--sandbox", "--sandbox safe"),
        (agy, "--sandbox=false", "--sandbox weakens"),
        (agy, "--gemini_dir=/elsewhere", "no: `--gemini_dir`: Choose the account instead."),
        (agy, "--mode plan --effort low", "thinks low, --mode plain"),
        (agy, "--mode accept-edits", "--mode weakens"),
        (copilot, "--effort high --no-auto-update --deny-tool x", "thinks high, --no-auto-update safe, --deny-tool plain"),
        (copilot, "--yolo", "--yolo weakens"),
        (copilot, "--config-dir /elsewhere", "no: `--config-dir`: Choose the account instead."),
    ];
    for (facts, line, comes_to) in table {
        assert_eq!(is(facts, line), *comes_to, "{} {line}", facts.name);
    }
    // What nobody needs to have asked for, and nothing else.
    let safe = |facts: &Facts| facts.flags.these.iter().filter(|it| it.means == Means::Safe).map(|it| it.name).collect::<Vec<_>>().join(" ");
    assert_eq!(
        all().each_ref().map(safe),
        ["--provider --models --tui-mode --use-theme --offline --verbose --no-mcp", "--verbose", "--no-alt-screen --strict-config", "--sandbox", "--no-auto-update"]
    );
}

/// What of a project's flags whoever isn't the user gets.
#[test]
fn only_a_safe_flag_reaches_one_that_nobody_started_by_hand() {
    let [pi, claude, codex, agy, copilot] = &all();
    for (facts, line, safe) in [
        (pi, "--offline --verbose", "--offline --verbose"),
        (claude, "--verbose --dangerously-skip-permissions --new-one", "--verbose"),
        (codex, "--no-alt-screen --dangerously-bypass-approvals-and-sandbox --search", "--no-alt-screen"),
        (copilot, "--allow-all --no-auto-update --deny-tool x", "--no-auto-update"),
        (agy, "--dangerously-skip-permissions --sandbox", "--sandbox"),
        (agy, "--sandbox=false --mode plan", ""),
    ] {
        let all: Vec<_> = to_save(facts, &of(line)).unwrap().into_iter().filter(|it| it.is_safe()).collect();
        assert_eq!(join(&words(&all)), safe, "{} {line}", facts.name);
    }
}

/// Each flag of each harness, with a secret in every place where one could stand.
#[test]
fn a_refusal_names_a_flag_and_never_what_stands_behind_it() {
    const SECRET: &str = "s3cret";
    let mut refused = 0;
    for facts in &all() {
        let names = facts.flags.these.iter().map(|it| it.name).chain(["--config", "--s3cret-s3cret-s3cret-s3cret-s3cret-s3cret-s3cret", "-s3cret", "--x:s3cret", "s3cret", "--=s3cret", "--x s3cret"]);
        for name in names {
            for line in
                [format!("{name} {SECRET}"), format!("{name}={SECRET}"), format!("{name} {SECRET} {SECRET}"), format!("--model a {name} {SECRET} --model b"), format!("{name} hooks.{SECRET}={SECRET}")]
            {
                let words: Vec<String> = line.split(' ').map(String::from).collect();
                let all = said(facts, None, None, &words);
                let weak = all.as_ref().map_or(Ok(()), |all| only_harmless(facts, &all.others));
                for why in [all.err(), weak.err()].into_iter().flatten() {
                    refused += 1;
                    assert!(why.code() == ErrorCode::BadArguments && !why.message().contains(SECRET), "{line}: {why:?}");
                }
            }
        }
    }
    assert!(refused > 200);
}

/// Defaults stand first and a start's own after them. What it says anew, in whichever spelling, takes the place of the saved one.
#[test]
fn a_choice_in_another_spelling_takes_the_place_of_the_first() {
    let [pi, claude, codex, ..] = &all();
    let come = |facts: &Facts, saved: &str, own: &str| {
        let own = said(facts, None, None, &of(own)).unwrap().others;
        merged(facts, &to_save(facts, &of(saved)).unwrap(), &own).map(|all| join(&words(&all)))
    };
    for (facts, saved, own, comes) in [
        (codex, "-s read-only --search", "--sandbox=workspace-write", "--search --sandbox=workspace-write"),
        (codex, "-c sandbox_mode=read-only", "-s workspace-write", "-s workspace-write"),
        (codex, "-c a.b=1 -c c=1", r#"-c 'a."b"=2'"#, r#"-c c=1 -c 'a."b"=2'"#),
        (claude, "--verbose --add-dir /a /b", "--add-dir /c", "--verbose --add-dir /c"),
        (claude, "--verbose", "", "--verbose"),
        (claude, "--permission-mode plan --add-dir /x", "", "--permission-mode plan --add-dir /x"),
        (codex, "--search", "-c foo=1", "--search -c foo=1"),
        (pi, "--offline", "--verbose", "--offline --verbose"),
    ] {
        assert_eq!(come(facts, saved, own).unwrap(), comes);
    }
    let full = ["--new x"; FLAG_WORDS_MAX / 2].join(" ");
    assert_eq!(code(&come(claude, "--verbose", &full)), Some(ErrorCode::BadArguments), "together they are too many");
    // A model isn't saved among them: it would stand beside the one that is chosen.
    for (facts, line) in [(claude, "--model opus"), (codex, "-c model_reasoning_effort=high")] {
        assert_eq!(code(&to_save(facts, &of(line))), Some(ErrorCode::BadArguments), "{line}");
    }
}

#[test]
fn an_agent_asks_less_if_anybody_can_say_so() {
    let [_, claude, codex, ..] = &all();
    let less = |facts: &Facts, now: &str, before: &str| weakens(&to_save(facts, &of(now)).unwrap(), &to_save(facts, &of(before)).unwrap());
    for (facts, now, before, is) in [
        (claude, "", "", false),
        (claude, "--verbose", "", false),
        (claude, "", "--verbose", false),
        (claude, "", "--add-dir /a", false),
        (claude, "--nobody-knows", "", true),
        (claude, "--permission-mode plan", "", false),
        (claude, "", "--permission-mode plan", true),
        (claude, "", "--dangerously-skip-permissions", false),
        (claude, "--b", "--a --b --verbose", false),
        (claude, "--b --a", "--a --b", true),
        (claude, "--a --a", "--a", true),
        (codex, "-s workspace-write", "-s read-only", true),
        (codex, "-s read-only --search", "-s read-only", false),
    ] {
        assert_eq!(less(facts, now, before), is, "{now:?} after {before:?}");
    }
    // The user's own switch counts where no flag says how much it asks.
    let with_switch = |line: &str| {
        let mut all = to_save(codex, &of(line)).unwrap();
        never_asks(codex, &mut all);
        join(&words(&all))
    };
    assert_eq!((with_switch("--search"), with_switch("-a on-request")), ("--search --dangerously-bypass-approvals-and-sandbox".into(), "-a on-request".into()));
}
