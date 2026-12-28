//! Every command of the catalogue can be typed, and the help says which of them this caller may use.

use std::fs;

use deckhand_protocol::{
    catalogue::{given::Named, names},
    command::CommandName,
};
use serde_json::json;

use crate::rig::{Core, Desk, Running, TOKEN};

/// The example of each command goes as that command to the engine. So there is one spelling of it, from the help to the core.
#[test]
fn each_example_reaches_the_core() {
    examples_reach_the_core(4);
}
#[test]
#[ignore = "the same for long: each of them"]
fn each_example_reaches_the_core_at_length() {
    examples_reach_the_core(1);
}
/// `one_in`: of so many commands one.
fn examples_reach_the_core(one_in: usize) {
    let mut core = Core::of(json!({ "kind": "agent", "agent": "agt_1", "level": "free", "token": TOKEN }));
    let work = core.desk.work();
    fs::create_dir(work.join("word-count")).unwrap();
    fs::write(work.join("word-count/plugin.toml"), "name = \"Words\"\n").unwrap();
    let mut asked = 0;
    for named in Named::all().step_by(one_in) {
        let Named::Command(command) = named else { continue };
        // (it is answered without the core)
        if command == CommandName::Help {
            continue;
        }
        let line = names::line(named, named.entry().example);
        if !["request.", "confirm."].iter().any(|engines| command.as_str().starts_with(engines)) {
            core.is_busy(command.as_str());
        }
        let runs = Running::new(&mut core.desk.deckhand(&line)).feed("a text\n");
        let (sent, ran) = core.sent_by(runs);
        assert_eq!(sent.iter().map(|it| it["type"].as_str().unwrap()).collect::<Vec<_>>(), [command.as_str()], "{line}: {ran:?}");
        // A path is a whole one by then: the core stands in no folder.
        for path in line.split(' ').filter(|word| *word == "notes/plan.md") {
            assert!(sent[0].to_string().contains(&format!("{}/{path}", work.display())), "{line}: {}", sent[0]);
        }
        // More than an agent has at first can be given to it. What only the user may isn't offered to one.
        assert!(ran.code != Some(2) && !ran.err.contains("(user_only)"), "{line}: {ran:?}");
        asked += 1;
    }
    assert!(asked * one_in > 200, "{asked}");
}

#[test]
fn what_a_line_names_is_read() {
    let mut core = Core::new();
    let work = core.desk.work();
    fs::create_dir_all(work.join("word-count/src/.git")).unwrap();
    fs::write(work.join("word-count/plugin.toml"), "name = \"Words\"\n").unwrap();
    fs::write(work.join("word-count/src/main.js"), "count()").unwrap();
    fs::write(work.join("word-count/src/.git/config"), "hidden").unwrap();
    fs::write(work.join("shot.png"), b"\x89PNG\r\n\x1a\n1234").unwrap();
    for command in ["agent.reply", "agent.send", "plugin.propose", "file.trash", "skill.write"] {
        core.is_busy(command);
    }
    let mut sent = |line: &str, input: &str| {
        let runs = Running::new(&mut core.desk.deckhand(line)).feed(input);
        core.sent_by(runs).0.remove(0)
    };
    assert_eq!(sent("agent reply mail_3 -", "Port 3000.\nOr 3001.\n")["text"], "Port 3000.\nOr 3001.");
    // (a file's text is that text to its last line end)
    assert_eq!(sent("skill write update deploy --version 3 --body -", "# Deploy\n")["body"], "# Deploy\n");
    assert_eq!(sent("agent reply --args -", r#"{"mail": "mail_3", "text": "Port 3000.\n"}"#), json!({ "type": "agent.reply", "mail": "mail_3", "text": "Port 3000.\n" }));
    assert_eq!(sent("plugin propose word-count word-count", "")["files"], json!({ "plugin.toml": "name = \"Words\"\n", "src/main.js": "count()" }));
    assert_eq!(sent("agent send agt_5 Look --images shot.png", "")["images"], json!([{ "mime": "image/png", "data": "iVBORw0KGgoxMjM0" }]));
    assert_eq!(
        sent("file trash old.md ../build ~/x '~/y' @types/node", "")["paths"],
        json!([format!("{}/old.md", work.display()), format!("{}/../build", work.display()), "~/x", "~/y", format!("{}/@types/node", work.display())])
    );
    // What can't be read is said before anything is sent.
    fs::write(work.join("latin1.txt"), b"\xe4").unwrap();
    std::os::unix::fs::symlink("/etc/passwd", work.join("word-count/link")).unwrap();
    (0..1001).for_each(|i| fs::create_dir_all(work.join(format!("many/{i}"))).unwrap());
    for (line, why) in [
        ("agent send agt_5 Look --images none.png", "none.png can't be read: "),
        ("agent send agt_5 Look --images latin1.txt", "latin1.txt isn't a picture."),
        ("agent send agt_5 Look --images /dev/zero", "/dev/zero isn't a plain file."),
        ("plugin propose word-count word-count", "/link isn't a plain file."),
        ("plugin propose word-count none", "none can't be read: "),
        ("plugin propose word-count many", "many has more than 1000 files and folders"),
    ] {
        let ran = core.desk.run(line);
        assert!(ran.code == Some(2) && ran.err.contains(why), "{line}: {ran:?}");
    }
    assert!(core.asked().is_empty());
}

#[test]
fn help_says_what_this_caller_may_use() {
    let everything = Desk::new().run("help");
    assert!(everything.code == Some(0) && everything.out.contains("\nThis is all there is, for Deckhand couldn't be asked what you may use of it: \"cannot connect"), "{everything:?}");
    let mut core = Core::of(json!({ "kind": "agent", "agent": "agt_1", "level": "strict", "token": TOKEN }));
    let help = |core: &Core, line: &str| {
        let ran = core.desk.run(line);
        assert!(ran.code == Some(0) && ran.err.is_empty() && !ran.out.contains("couldn't be asked"), "{line}: {ran:?}");
        ran.out
    };
    // However it is asked for.
    let page = help(&core, "help browser click");
    assert!(page.starts_with("deckhand browser click <tab>") && page.contains("Example:\n  deckhand browser click tab_7 ref=e12\n"), "{page}");
    for line in ["browser click --help", "browser click -h", "browser click tab_7 --x 3 --help", "deckhand help browser.click"] {
        assert_eq!(help(&core, line), page, "{line}");
    }
    assert_eq!([help(&core, "--help"), help(&core, "-h")], [help(&core, "help"), help(&core, "help")]);
    assert_eq!([help(&core, "skill --help"), help(&core, "skill -h")], [help(&core, "help skill"), help(&core, "help skill")]);
    // An agent isn't told of what it can't use, and hears so if it asks for just that.
    assert!(everything.out.contains("\n  quit ") && !help(&core, "help").contains("\n  quit "));
    assert!(help(&core, "help quit").contains("You may not use this now."));
    assert!(core.asked().is_empty(), "the hello says it all");
    let ran = core.desk.run("help brwser");
    assert!(ran.code == Some(2) && ran.err.contains("There is no command “brwser”."), "{ran:?}");
}

/// No page of the help is longer than an answer may be.
#[test]
fn the_help_fits_its_budget() {
    let desk = Desk::new();
    let groups: std::collections::BTreeSet<_> = Named::all().map(|named| named.words().split(' ').next().unwrap().to_owned()).collect();
    for about in groups.into_iter().chain([String::new()]) {
        let ran = desk.run(&format!("help {about}"));
        assert!(ran.code == Some(0) && ran.out.len() <= deckhand_protocol::catalogue::ANSWER_BYTES as usize, "{about}: {}", ran.out.len());
    }
}

#[test]
fn an_unknown_local_folder_cannot_be_substituted_by_the_session_folder() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let mut core = Core::new();
    core.is_busy("file.trash");
    let mut lines = vec![core.desk.program("/bin/sh")];
    lines[0].args(["-c", "mkdir gone && cd gone && rmdir ../gone && exec deckhand file trash old.md"]);
    // (macOS has no such names)
    let folder = core.desk.work().join(OsStr::from_bytes(b"work-\xff"));
    let made = fs::create_dir(&folder);
    assert!(made.is_ok() || cfg!(target_os = "macos"), "{made:?}");
    if made.is_ok() {
        lines.push(core.desk.deckhand("file trash old.md"));
        lines[1].current_dir(folder);
    }
    for mut line in lines {
        let (sent, ran) = core.sent_by(Running::new(&mut line));
        assert!(ran.code == Some(2) && ran.err.contains("ive the whole path."), "{ran:?}");
        assert!(sent.is_empty(), "{sent:?}");
    }
}

#[test]
fn filtered_help_does_not_suggest_a_command_the_caller_cannot_use() {
    let core = Core::of(json!({
        "kind":"agent","agent":"agt_1","level":"strict","token":TOKEN
    }));
    assert!(!core.desk.run("help").out.contains("\n  quit "));
    let ran = core.desk.run("help qui");
    assert_eq!(ran.code, Some(2));
    assert!(!ran.err.contains("`deckhand quit`"), "{ran:?}");
}

#[test]
fn do_runs_the_installed_host_with_the_script_arguments() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::Command;

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("bin");
    fs::create_dir(&path).unwrap();
    // The host must come from the installation, never the folder holding a link to the CLI.
    symlink("/usr/bin/true", path.join("deckhand-plugin-host")).unwrap();
    for (program, host) in [("deckhand", "deckhand-plugin-host"), ("Contents/MacOS/deckhand-cli", "Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-plugin-host")] {
        let bin = folder.path().join(program);
        let host = folder.path().join(host);
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::create_dir_all(host.parent().unwrap()).unwrap();
        fs::copy(crate::rig::cli(), &bin).unwrap();
        fs::write(&host, "#!/bin/sh\nprintf '%s\\n' \"$@\"\nexit 7\n").unwrap();
        fs::set_permissions(host, fs::Permissions::from_mode(0o755)).unwrap();
        let link = path.join(bin.file_name().unwrap());
        symlink(&bin, &link).unwrap();
        for cli in [bin, link] {
            let result = Command::new(&cli).env_clear().args(["do", "a script.js", "--", "two words"]).output().unwrap();
            assert_eq!(result.status.code(), Some(7), "{cli:?}: {result:?}");
            assert_eq!(result.stdout, b"do\na script.js\n--\ntwo words\n");
        }
    }
}
