//! Spec parsing, validation, slugs, IDs, cwd/program resolution, ports, and secret redaction.

use deckhand_protocol::{
    error::ErrorCode,
    id::{PluginId, ServiceId},
    limits::SERVICE_TOML_BYTES_MAX,
    plugin::{RestartPolicy, ServiceSpec, StartPolicy},
};
use proptest::prelude::*;

use super::{disk, place, put_exec};
use crate::{
    engine::{
        io::Outside,
        testing::{Desk, HOME, a_worker},
    },
    services::{
        CommandLine, ExternalPortOwner, Owner, Secrets, from_spec, launch_argv, parse, parse_id, plugin_id, port_busy_note, program_candidates, resolve_cwd, resolve_on_disk, shell_is_posix, slug_of,
        slug_ok, user_id,
    },
};

const BASE: &str = "name = \"Web\"\nargv = [\"/bin/cat\"]\n";

#[test]
fn spec_accepts_valid_and_normalizes_defaults() {
    let min = parse(BASE).unwrap();
    assert_eq!(min.name.as_str(), "Web");
    assert_eq!(min.restart, RestartPolicy::OnFailure);
    assert_eq!(min.start, StartPolicy::Deckhand);
    assert_eq!(min.health_port, None);
    assert!(min.ports.is_empty());
    assert_eq!(min.command, CommandLine::Argv(vec!["/bin/cat".into()]));

    let full = "name = \"Docs site\"\ndescription = \"mkdocs on 8000\"\nargv = [\"/bin/cat\", \"-u\"]\ncwd = \"~/src/docs\"\nports = [8787, 8788]\nopen = \"http://127.0.0.1:8787/\"\nhealth = \"tcp:8787\"\nrestart = \"always\"\nstart = \"login\"\npass_env = [\"OPENAI_API_KEY\"]\n";
    let parsed = parse(full).unwrap();
    assert_eq!(parsed.name.as_str(), "Docs site");
    assert_eq!(parsed.description.as_ref().map(|d| d.as_str()), Some("mkdocs on 8000"));
    assert_eq!(parsed.ports, vec![8787, 8788]);
    assert_eq!(parsed.health_port, Some(8787));
    assert_eq!(parsed.restart, RestartPolicy::Always);
    assert_eq!(parsed.start, StartPolicy::Login);
    assert_eq!(parsed.pass_env, vec!["OPENAI_API_KEY"]);
    assert_eq!(parsed.open.as_ref().map(|u| u.as_str()), Some("http://127.0.0.1:8787/"));

    let cmd_spec = parse("name = \"Dev\"\ncmd = \"npm run dev\"\nstart = \"manual\"\nrestart = \"never\"\n").unwrap();
    assert_eq!(cmd_spec.command, CommandLine::Cmd("npm run dev".into()));
    assert_eq!(cmd_spec.start, StartPolicy::Manual);
    assert_eq!(cmd_spec.restart, RestartPolicy::Never);
}

#[test]
fn spec_refuses_bad_fields_sections_nul_size_and_deckhand_env() {
    let cases: &[(&str, &str)] = &[
        ("", "empty"),
        ("argv = [\"/bin/cat\"]\n", "missing field `name`"),
        ("name = \"Web\"\n", "`argv` or `cmd`"),
        ("name = \"Web\"\nargv = [\"/bin/cat\"]\ncmd = \"x\"\n", "`argv` or `cmd`"),
        ("name = \"Web\"\nargv = [\"bin/cat\"]\n", "whole path"),
        ("name = \"Web\"\nargv = []\n", "`argv` is empty"),
        ("name = \"a\\nb\"\nargv = [\"/bin/cat\"]\n", "one line"),
        ("name = \" \"\ncmd = \"echo hi\"\n", "`name`"),
        ("name = \"demo\"\ncmd = \"   \"\n", "`cmd` is empty"),
        ("name = \"demo\"\nargv = [\"/bin/echo\", \"a\\u0000b\"]\n", "NUL"),
        ("name = \"demo\"\ncmd = \"echo hi\"\n[section]\nk = 1\n", "Sections"),
        ("name = \"demo\"\ncmd = \"echo hi\"\ninline = { a = 1 }\n", "Inline tables"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nname = \"again\"\n", "duplicate"),
        ("name = \"demo\"\ncmd = \"echo hi\"\ncolour = \"red\"\n", "unknown field"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nenv = \"A=1\"\n", "unknown field"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nstart = \"boot\"\n", "unknown variant"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nrestart = \"sometimes\"\n", "unknown variant"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nports = [80]\n", "`ports`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nports = [8787, 8787]\n", "`ports`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nports = [1024,1025,1026,1027,1028,1029,1030,1031,1032]\n", "`ports`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nhealth = \"tcp:8787\"\n", "`health`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nports = [8787]\nhealth = \"tcp:+8787\"\n", "`health`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nports = [8787]\nhealth = \"tcp:08787\"\n", "`health`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nports = [8787]\nhealth = \"http://127.0.0.1:8787\"\n", "`health`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nports = [8787]\nopen = \"http://127.0.0.1:9000/\"\n", "`open`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\nports = [8787]\nopen = \"http://example.com:8787/\"\n", "`open`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\ncwd = \"../up\"\n", "`cwd`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\npass_env = [\"DECKHAND_TOKEN\"]\n", "Deckhand's own"),
        ("name = \"demo\"\ncmd = \"echo hi\"\npass_env = [\"DECKHAND_SOCKET\"]\n", "Deckhand's own"),
        ("name = \"demo\"\ncmd = \"echo hi\"\npass_env = [\"1BAD\"]\n", "`pass_env`"),
        ("name = \"demo\"\ncmd = \"echo hi\"\npass_env = [\"BAD-NAME\"]\n", "`pass_env`"),
    ];
    for &(toml, want) in cases {
        let err = parse(toml).expect_err(toml);
        assert!(err.message().contains(want), "for {toml:?}: expected {want:?}, got {:?}", err.message());
    }
    // More than 32 pass_env entries refused.
    let many_env: Vec<String> = (0..33).map(|i| format!("\"VAR_{i}\"")).collect();
    let too_many_env = format!("{BASE}pass_env = [{}]\n", many_env.join(","));
    assert!(parse(&too_many_env).unwrap_err().message().contains("`pass_env`"));

    // Over 64 KiB refused with TooLarge.
    let huge = format!("{BASE}# {}\n", "a".repeat(SERVICE_TOML_BYTES_MAX));
    assert_eq!(parse(&huge).unwrap_err().code(), ErrorCode::TooLarge);

    // Raw NUL byte refused.
    assert_eq!(parse("name = \"x\"\ncmd = \"a\0b\"\n").unwrap_err().code(), ErrorCode::BadArguments);

    // Direct `from_spec` (e.g. plugin manifests constructed in memory) also runs `ServiceSpec::check`.
    let bad_in_mem = ServiceSpec {
        name: "demo".into(),
        description: None,
        argv: Some(vec!["/bin/cat".into()]),
        cmd: None,
        cwd: None,
        pass_env: Some(vec!["DECKHAND_TOKEN".into()]),
        ports: None,
        health: None,
        open: None,
        restart: None,
        start: None,
    };
    assert!(from_spec(bad_in_mem).unwrap_err().message().contains("Deckhand's own"));
}

#[test]
fn slug_and_id_rules() {
    for byte in 0_u8..=255 {
        let name = format!("A{}b", byte as char);
        let slug = slug_of(&name);
        assert!(slug_ok(&slug), "byte {byte}: invalid slug {slug:?}");
    }
    assert!(slug_ok(&slug_of(&"x".repeat(200))));
    assert!(slug_of(&"x".repeat(200)).len() <= 36);
    assert_eq!(slug_of("   "), "service");
    assert_eq!(slug_of("My Web Server"), "my-web-server");

    assert_eq!(parse_id(&user_id("web").unwrap()), Some((Owner::User, "web".into())));
    let plugin = PluginId::named("docs").unwrap();
    assert_eq!(parse_id(&plugin_id(&plugin, "site").unwrap()), Some((Owner::Plugin { plugin }, "site".into())));
    for bad in ["u/../x", "m/web", "u/", "u/-bad", "u/UPPER", "p/docs/", "p/docs/a/b"] {
        if let Ok(id) = ServiceId::named(bad) {
            assert_eq!(parse_id(&id), None, "should reject {bad:?}");
        }
    }
}

#[test]
fn cwd_resolution_rules() {
    let home = place(HOME);
    let base = place("/srv/plugin");
    assert_eq!(resolve_cwd(&home, &home, None).unwrap(), home);
    assert_eq!(resolve_cwd(&home, &home, Some("")).unwrap(), home);
    assert_eq!(resolve_cwd(&home, &home, Some("~")).unwrap(), home);
    assert_eq!(resolve_cwd(&home, &home, Some("~/src/docs")).unwrap(), place(&format!("{HOME}/src/docs")));
    assert_eq!(resolve_cwd(&home, &home, Some("src/docs")).unwrap(), place(&format!("{HOME}/src/docs")));
    assert_eq!(resolve_cwd(&base, &home, Some("sub")).unwrap(), place("/srv/plugin/sub"));
    assert_eq!(resolve_cwd(&home, &home, Some("/tmp/work")).unwrap(), place("/tmp/work"));
    assert!(resolve_cwd(&home, &home, Some("../etc")).is_err());
    assert!(resolve_cwd(&home, &home, Some("~/../etc")).is_err());
    assert!(resolve_cwd(&home, &home, Some("a\nb")).is_err());
}

#[test]
fn argv0_skips_relative_path_entries_and_resolves_cmd_shell() {
    let desk = Desk::new();
    let files = disk(&desk);
    put_exec(&files, "/opt/tools/svcprog", "#!/bin/sh\n");
    // Non-executable file earlier on PATH must be skipped.
    files.put("/usr/local/bin/svcprog", "not executable");
    files.mode("/usr/local/bin/svcprog", 0o644);
    put_exec(&files, "/bin/zsh", "#!/bin/sh\n");

    let cmd_argv = CommandLine::Argv(vec!["svcprog".into(), "--serve".into()]);
    // Only relative / empty PATH entries -> zero candidates (never looks up relative to cwd).
    let rel_only = program_candidates(&cmd_argv, Some(".:./bin:relative/dir::"), None).unwrap();
    assert!(rel_only.is_empty(), "relative PATH entries must be ignored: {rel_only:?}");

    // Missing PATH -> Busy (`launch::not_now`).
    assert_eq!(program_candidates(&cmd_argv, None, None).unwrap_err().code(), ErrorCode::Busy);

    // Mixed PATH: skips relative, skips non-exec /usr/local/bin/svcprog, finds /opt/tools/svcprog.
    let cands = program_candidates(&cmd_argv, Some("relative::/usr/local/bin:/opt/tools"), None).unwrap();
    let mut worker = a_worker(files.files());
    let resolved = resolve_on_disk(worker.files(), &cands).unwrap();
    assert_eq!(resolved, Some(place("/opt/tools/svcprog")));

    // `cmd` resolves to login shell from SHELL.
    let cmd_shell = CommandLine::Cmd("echo hi".into());
    let shell_cands = program_candidates(&cmd_shell, None, Some("/bin/zsh")).unwrap();
    assert_eq!(resolve_on_disk(worker.files(), &shell_cands).unwrap(), Some(place("/bin/zsh")));

    // POSIX vs non-POSIX shell invocation for S2 seam.
    assert!(shell_is_posix(&place("/bin/zsh")));
    assert!(shell_is_posix(&place("/bin/bash")));
    assert!(!shell_is_posix(&place("/opt/homebrew/bin/fish")));
    assert!(!shell_is_posix(&place("/usr/local/bin/fish-3.7")));
    let (exe, args) = launch_argv(&cmd_shell, &place("/bin/zsh"));
    assert_eq!((exe, args), (place("/bin/zsh"), vec!["-l".into(), "-c".into(), "echo hi".into(), "sh".into()]));
    let (exe, args) = launch_argv(&cmd_shell, &place("/opt/homebrew/bin/fish"));
    assert_eq!((exe, args), (place("/bin/sh"), vec!["-c".into(), "echo hi".into(), "sh".into()]));
}

#[test]
fn secrets_redacts_env_values_lines_overlaps_and_before_cutting() {
    let val_a = ["alpha", "Secret", "99"].concat();
    let val_b = ["Secret", "99", "omega"].concat();
    let multiline = format!("line1\n{}\nshort\n", ["multi", "Line", "Key42"].concat());
    let short_val = "abc"; // < 4 bytes: not redacted as env secret
    let secrets = Secrets::new([val_a.as_str(), val_b.as_str(), multiline.as_str(), short_val]);

    // Overlapping values and multiline (>= 4 bytes) redacted with NO unmatched suffix leaking; short (< 4 bytes) preserved.
    let text = format!("prefix {} and {} and {} end", ["alpha", "Secret", "99", "omega"].concat(), ["multi", "Line", "Key42"].concat(), short_val);
    let hidden = secrets.hide(&text);
    assert_eq!(hidden, "prefix [REDACTED] and [REDACTED] and abc end", "overlapping values must not leak unmatched suffix: {hidden}");
    assert!(!hidden.contains("omega") && !hidden.contains("alpha") && !hidden.contains("Secret") && !hidden.contains(&["multi", "Line", "Key42"].concat()), "{hidden}");
    assert!(hidden.contains(short_val), "{hidden}");

    // Self-overlapping repeated secret leaves no unmatched suffix visible.
    let self_overlap = Secrets::new(["abab"]);
    assert_eq!(self_overlap.hide("x ababab y"), "x [REDACTED] y");

    // Unseen characters INSIDE a secret value do not bypass redaction.
    let with_unseen = "x alpha\u{200b}Secret\u{202e}99 y";
    let hidden_unseen = secrets.hide(with_unseen);
    assert_eq!(hidden_unseen, "x [REDACTED] y", "unseen chars inside secret must not bypass redaction: {hidden_unseen}");

    // Actual ANSI escape sequences INSIDE a secret value (and combined with unseen chars) do not bypass redaction.
    let with_ansi = "x alpha\x1b[31mSecret\x1b[0m99 y";
    let hidden_ansi = secrets.hide(with_ansi);
    assert_eq!(hidden_ansi, "x [REDACTED] y", "ANSI inside secret must not bypass redaction: {hidden_ansi}");
    let with_both = "x alpha\x1b[1;33m\u{200b}Secret\x1b[0m\u{feff}99 y";
    assert_eq!(secrets.hide(with_both), "x [REDACTED] y");

    // Redaction happens BEFORE cutting so a trailing secret isn't exposed half-cut.
    let before_cut = format!("1234567890{}", val_a);
    let cut = secrets.cut_line(&before_cut, 16);
    assert!(!cut.as_str().contains("alpha") && !cut.as_str().contains("Secret"), "{cut:?}");

    // Busy external port note reports owner cleanly and hides secrets.
    let note = port_busy_note(8787, Some(&ExternalPortOwner { pid: 4242, name: Some(format!("srv-{}", val_a)) }), &secrets);
    assert!(note.told().contains("8787") && note.told().contains("4242") && !note.told().contains(&val_a), "{}", note.told());
    let anon = port_busy_note(8787, None, &secrets);
    assert!(anon.told().contains("8787") && anon.told().contains("another program"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn slug_of_always_produces_valid_slug(name in ".*") {
        let slug = slug_of(&name);
        prop_assert!(slug_ok(&slug), "invalid slug {slug:?} from {name:?}");
        prop_assert!(user_id(&slug).is_some());
    }
}
