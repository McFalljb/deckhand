//! `service.toml` is used in place, so what v1 took is taken and what it refused is refused: the example in its
//! guide, and the cases of its own tests (`service_spec_rules` in src/core/services_test.odin, and
//! src/core/parser_callers_test.odin).

use deckhand_protocol::{
    command::automation::{ServiceListReply, ServiceSave},
    plugin::{RestartPolicy, ServiceSpec, StartPolicy},
};

use crate::toml;

fn read(text: &str) -> Result<ServiceSpec, String> {
    serde_json::from_value(toml::read(text)?).map_err(|why| why.to_string())
}

const BASE: &str = "name = \"Web\"\nargv = [\"/bin/cat\"]\n";

#[test]
fn the_example_of_the_guide() {
    let spec = read(
        r#"
name = "Docs site"               # required: one line, at most 80 bytes
description = "mkdocs on 8000"   # optional
argv = ["mkdocs", "serve", "-a", "127.0.0.1:8000"]  # the program and its arguments, or:
# cmd = "npm run dev"            # a command line, run by your login shell
cwd = "~/src/docs"               # optional: absolute, ~/…, or under your home folder (default ~)
ports = [8000]                   # the ports it listens on (1024-65535, at most 8)
health = "tcp:8000"              # optional: it is healthy while something answers on that port
open = "http://127.0.0.1:8000/"  # optional: what Open shows (a port in ports)
restart = "on-failure"           # on-failure (the default), always or never
start = "deckhand"               # deckhand (when Deckhand's core starts; the default) or manual
pass_env = ["OPENAI_API_KEY"]    # optional: names passed from your login environment
"#,
    )
    .unwrap();
    assert_eq!((spec.restart, spec.start, spec.cwd.as_deref()), (Some(RestartPolicy::OnFailure), Some(StartPolicy::Deckhand), Some("~/src/docs")));
}

/// (and `start = "login"`, which v1 kept for later)
#[test]
fn what_v1_took() {
    let full = "name = \"Web\"\nargv = [\n  \"/bin/cat\",\n  \"-u\",\n]\nports = [8787]\nopen = \"http://127.0.0.1:8787/\"\nhealth = \"tcp:8787\"\nrestart = \"always\"\nstart = \"manual\"\ncwd = \"~/x\"\npass_env = [\"OPENAI_API_KEY\"]\ndescription = \"d\"\n";
    for text in [BASE, "name = \"Web\"\ncmd = \"npm run dev\"\n", full, "name = 'Web'\nargv = ['/bin/cat', '-u',]\nports = [8787,]\n"] {
        read(text).unwrap_or_else(|why| panic!("{why}\n{text}"));
    }
    for more in [
        "description = \"\"\"\ntwo\nlines\"\"\"\n",
        "ports = [1024, 65535]\nopen = \"https://[::1]:65535/a?b#c\"\n",
        "ports = [8787]\nopen = \"http://localhost:8787\"\n",
        "restart = \"never\"\n",
        "start = \"login\"\n",
        "cwd = \"a..b/c\"\n",
        "open = \"\"\n",
        "health = \"tcp:8787\"\nports = [8787]\n",
        "pass_env = []\nports = []\n",
    ] {
        read(&format!("{BASE}{more}")).unwrap_or_else(|why| panic!("{why}\n{more}"));
    }
}

/// What is shown of a name isn't what stands in the file, and a name of nothing but signs nobody sees is none.
#[test]
fn a_name_is_cleaned_when_it_is_shown() {
    let named = |name: &str| read(&format!("name = \"{name}\"\ncmd = \"x\"\n"));
    for (name, shown) in [(r"My\tweb  site", "My web site"), (r"\u202eWeb\u202c ", "Web"), (r"a\u001b[1mb", "a [1mb"), (r"a\u2028b", "a b")] {
        assert_eq!(ServiceSpec::label(&named(name).unwrap().name).as_str(), shown, "{name}");
    }
    for bad in ["", " ", r"\t", r"\u202e\u200f", r"a\rb", r"a\u0000b", &"a".repeat(81)] {
        assert!(named(bad).unwrap_err().contains(if bad.contains("0000") { "zero byte" } else { "`name`" }), "{bad:?}");
    }
    assert!(named(&"a".repeat(80)).is_ok());
    assert_eq!(ServiceSpec::label("\"two\nlines\"").as_str(), "\"two lines\"");
}

/// The editor shows the text itself: with its comments, and also when it isn't a spec at the moment.
#[test]
fn a_services_text_is_given_as_it_is() {
    let (approved, file) = ("# mine\nname = \"Web\"  # docs\ncmd = \"x\"\n", "name = \"We");
    let sent = serde_json::json!({ "services": [], "text": { "approved": approved, "file": file } });
    let reply: ServiceListReply = serde_json::from_value(sent.clone()).unwrap();
    assert_eq!(serde_json::to_value(reply).unwrap(), sent);
    assert!(read(approved).is_ok() && read(file).is_err());
}

#[test]
fn a_service_file_has_at_most_64_kib() {
    let save = |bytes| serde_json::from_value::<ServiceSave>(serde_json::json!({ "toml": "#".repeat(bytes) }));
    assert!(save(64 << 10).is_ok());
    assert!(save((64 << 10) + 1).unwrap_err().to_string().contains("64 KiB"));
}

#[test]
fn what_v1_refused() {
    let whole = [
        ("argv = [\"/bin/cat\"]\n", "missing field `name`"),
        ("name = \"Web\"\n", "`argv` or `cmd`"),
        ("name = \"Web\"\nargv = [\"/bin/cat\"]\ncmd = \"x\"\n", "`argv` or `cmd`"),
        ("name = \"Web\"\nargv = [\"bin/cat\"]\n", "whole path"),
        ("name = \"Web\"\nargv = []\n", "`argv` is empty"),
        ("name = \"a\\nb\"\nargv = [\"/bin/cat\"]\n", "one line"),
        ("name = \"\"\"\nline1\nline2\"\"\"\ncmd = \"echo hi\"\n", "one line"),
        ("name = \"bad\\q\"\ncmd = \"echo hi\"\n", ""),
        ("name = \" \"\ncmd = \"echo hi\"\n", "`name`"),
        ("name = \"demo\"\ncmd = \" \"\n", "`cmd` is empty"),
        ("name = \"demo\"\nargv = [\"/bin/echo\", \"before\\u0000after\"]\n", "zero byte"),
        ("name = \"demo\"\ncmd = \"echo \\U00000000hi\"\n", "zero byte"),
        ("name = \"demo\"\ndescription = \"a\\u0000b\"\ncmd = \"x\"\n", "zero byte"),
        ("", "missing field `name`"),
    ];
    let long = |key: &str, bytes: usize| (format!("{BASE}{key} = \"{}\"\n", "a".repeat(bytes)), format!("`{key}`"));
    let added = [
        ("name = \"Again\"\n", ""),
        ("[section]\n", "unknown field"),
        ("colour = \"red\"\n", "unknown field `colour`"),
        ("env = \"A=1\"\n", "unknown field `env`"),
        ("start = \"boot\"\n", "unknown variant"),
        ("restart = \"sometimes\"\n", "unknown variant"),
        ("ports = [80]\n", "`ports`"),
        ("ports = [-8787]\n", ""),
        ("ports = [70000]\n", ""),
        ("ports = [8787, 8787]\n", "`ports`"),
        ("ports = [1024, 1025, 1026, 1027, 1028, 1029, 1030, 1031, 1032]\n", "`ports`"),
        ("health = \"tcp:8787\"\n", "`health`"),
        ("health = \"http://x\"\n", "`health`"),
        ("ports = [8787]\nopen = \"http://127.0.0.1:9000/\"\n", "`open`"),
        ("ports = [8787]\nopen = \"http://example.com:8787/\"\n", "`open`"),
        ("ports = [8787]\nopen = \"http://127.0.0.1:8787@example.com/\"\n", "`open`"),
        ("ports = [8787]\nopen = \"http://127.0.0.1:8787/ x\"\n", "`open`"),
        ("cwd = \"../up\"\n", "`cwd`"),
        ("cwd = \"\"\n", "`cwd`"),
        ("cwd = \"..\\u0000x\"\n", "zero byte"),
        ("argv0 = \"x\"\n", "unknown field"),
        ("ports = \"8787\"\n", ""),
        ("ports = [\"8787\"]\n", ""),
        ("health = \"\"\n", "`health`"),
        ("pass_env = \"HOME\"\n", ""),
        ("pass_env = [\"DECKHAND_TOKEN\"]\n", "Deckhand's own"),
        ("pass_env = [\"1BAD\"]\n", "`pass_env`"),
    ];
    let added = added.into_iter().map(|(more, why)| (format!("{BASE}{more}"), why.to_string()));
    let whole = whole.into_iter().map(|(text, why)| (text.to_string(), why.to_string()));
    for (text, why) in whole.chain(added).chain([
        long("description", 513),
        long("cwd", 4097),
        (format!("name = \"x\"\ncmd = \"{}\"\n", "a".repeat((16 << 10) + 1)), "16 KiB".into()),
        (format!("name = \"x\"\nargv = [{}]\n", "\"a\",".repeat(65)), "64 words".into()),
    ]) {
        let refused = read(&text).expect_err(&text);
        assert!(refused.contains(&why), "{text}\nwanted {why:?}: {refused}");
    }
    assert!(read(&long("description", 512).0).is_ok() && read(&long("cwd", 4096).0).is_ok());
}
