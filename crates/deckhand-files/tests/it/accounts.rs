//! `accounts.json`, changed by Deckhand and by the real code of Pi's extension.

use deckhand_files::{
    accounts::{AccountsError, read, update},
    lock::LockError,
    write::WriteError,
};
use serde_json::{Map, Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, SystemTime},
};

const MOST: usize = 256 * 1024;

/// A program that adds accounts, one after the other, the way Pi does.
const PI: &str = r#"
import { updateAccounts } from "EXTENSION";
const [root, name, count] = process.argv.slice(2);
for (let n = 0; n < Number(count); n++) {
	await updateAccounts(root, (accounts) => ({ accounts: [...accounts, { name: `${name}-${n}`, method: "oauth-personal" }] }), 60000);
}
"#;

/// Makes it one file that any Node can run: `bun` comes with devbox, and a Node may be too old for TypeScript.
fn pi(folder: &Path) -> PathBuf {
    let (source, program) = (folder.join("pi.ts"), folder.join("pi.mjs"));
    fs::write(&source, PI.replace("EXTENSION", concat!(env!("CARGO_MANIFEST_DIR"), "/../../integrations/pi/lib/agy-accounts.ts"))).unwrap();
    let built = Command::new("bun").args(["build", "--target=node", "--packages=external", "--outfile"]).args([&program, &source]).output().expect("bun, which comes with devbox");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    program
}

fn runtime() -> &'static str {
    if Command::new("node").arg("--version").output().is_ok_and(|output| output.status.success()) { "node" } else { "bun" }
}

fn add(accounts: &mut Map<String, Value>, entry: Value) -> bool {
    accounts.entry("accounts").or_insert_with(|| json!([])).as_array_mut().unwrap().push(entry);
    true
}

/// Tries until Pi has let go of the lock.
fn patiently(file: &Path, change: impl Fn(&mut Map<String, Value>) -> bool) {
    let start = SystemTime::now();
    loop {
        match update(file, MOST, SystemTime::now(), &change) {
            Ok(()) => return,
            Err(AccountsError::Lock(LockError::Held(_))) if start.elapsed().unwrap() < Duration::from_secs(60) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => panic!("{error:?}"),
        }
    }
}

#[test]
fn deckhand_and_pi_lose_nothing_of_each_other() {
    let folder = tempfile::tempdir().unwrap();
    let program = pi(folder.path());
    let root = folder.path().join("antigravity");
    let file = root.join("accounts.json");
    fs::create_dir(&root).unwrap();
    // with an entry and keys that only a later version knows
    let before = json!({ "accounts": [{ "name": "old", "method": "oauth-personal", "later": [1] }, { "name": "?", "method": "new" }], "later": { "a": null } });
    fs::write(&file, before.to_string()).unwrap();
    let start = |name: &str, count: usize| Command::new(runtime()).arg(&program).arg(&root).args([name, &count.to_string()]).stdin(Stdio::null()).spawn().unwrap();

    // Pi takes over the lock of a program that was killed
    let mut killed = Command::new("true").spawn().unwrap();
    killed.wait().unwrap();
    fs::write(root.join("accounts.json.lock"), format!("{{\"pid\":{}}}", killed.id())).unwrap();
    assert!(start("first", 1).wait().unwrap().success());

    const EACH: usize = 25;
    let mut others: Vec<_> = (0..3).map(|n| start(&format!("pi{n}"), EACH)).collect();
    std::thread::scope(|scope| {
        for writer in 0..3 {
            let file = &file;
            scope.spawn(move || {
                for n in 0..EACH {
                    patiently(file, |accounts| add(accounts, json!({ "name": format!("core{writer}-{n}"), "method": "oauth-personal", "gcpProject": "p" })));
                }
            });
        }
    });
    for other in &mut others {
        assert!(other.wait().unwrap().success());
    }

    let after = read(&file, MOST).unwrap();
    let names: Vec<&str> = after["accounts"].as_array().unwrap().iter().map(|entry| entry["name"].as_str().unwrap()).collect();
    for writer in ["pi0", "pi1", "pi2", "core0", "core1", "core2"] {
        for n in 0..EACH {
            let name = format!("{writer}-{n}");
            assert_eq!(names.iter().filter(|found| **found == name).count(), 1, "{name}");
        }
    }
    assert_eq!((names.len(), &names[..2]), (6 * EACH + 3, &["old", "?"][..]));
    assert_eq!((&after["accounts"][0]["later"], &after["later"]), (&json!([1]), &json!({ "a": null })));
    let left: Vec<_> = fs::read_dir(&root).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(left, ["accounts.json"]);
}

/// A program that runs until it is dropped, at the latest.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        self.0.wait().unwrap();
    }
}

const WRITER: &str = "DECKHAND_TEST_ACCOUNTS_WRITER";

/// Not a test: the program that [`killed_writers_lose_nothing_of_the_others`] starts, by this name.
#[test]
fn a_writer_of_its_own() {
    let Ok(writer) = std::env::var(WRITER) else { return };
    let [file, name, count] = *writer.split('|').collect::<Vec<_>>() else { panic!("{writer}") };
    let start = SystemTime::now();
    for n in 0..count.parse::<usize>().unwrap() {
        patiently(Path::new(file), |accounts| add(accounts, json!({ "name": format!("{name}-{n}") })));
        if start.elapsed().unwrap() > Duration::from_secs(30) {
            return; // (whoever started it is gone)
        }
    }
}

#[test]
fn killed_writers_lose_nothing_of_the_others() {
    const EACH: usize = 20;
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("antigravity");
    let file = root.join("accounts.json");
    fs::create_dir(&root).unwrap();
    let start = |name: &str, count: usize| {
        let mut writer = Command::new(std::env::current_exe().unwrap());
        writer.args(["--exact", "accounts::a_writer_of_its_own"]).env(WRITER, format!("{}|{name}|{count}", file.display()));
        Running(writer.stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap())
    };
    let mut survivors = [start("a", EACH), start("b", EACH)];
    let was_one_at_work = || fs::read_to_string(&file).is_ok_and(|text| text.contains("victim"));
    let mut killed = 0;
    while survivors.iter_mut().any(|writer| writer.0.try_wait().unwrap().is_none()) || killed < 10 || !was_one_at_work() {
        let victim = start(&format!("victim{killed}"), usize::MAX);
        // (at another moment each time)
        std::thread::sleep(Duration::from_millis(10 + killed * 7 % 90));
        drop(victim);
        killed += 1;
    }
    for writer in &mut survivors {
        assert!(writer.0.wait().unwrap().success());
    }
    let after = read(&file, MOST).unwrap();
    let mut names: Vec<&str> = after["accounts"].as_array().unwrap().iter().map(|entry| entry["name"].as_str().unwrap()).collect();
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "none is there twice");
    for writer in ["a", "b"] {
        assert_eq!(names.iter().filter(|name| name.starts_with(&format!("{writer}-"))).count(), EACH, "{writer}");
    }

    // what they left goes with a later write, and nothing else does
    for left in ["json.lock.new-7-0123456789abcdef", "json.lock.stale-7-k3x9", "json.tmp-0123456789abcdef", "json.tmp-7-k3x9", "json.lock.new-x-7", "json.lock.old-7-a"] {
        fs::write(file.with_extension(left), "").unwrap();
    }
    let left = || {
        let mut names: Vec<_> = fs::read_dir(&root).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    };
    // (this takes over the lock of the last one that was killed, too)
    update(&file, MOST, SystemTime::now(), |_| true).unwrap();
    assert!(left().len() >= 7, "a new one may be another program's that is writing now");
    update(&file, MOST, SystemTime::now() + Duration::from_secs(120), |_| true).unwrap();
    assert_eq!(left(), ["accounts.json", "accounts.json.lock.new-x-7", "accounts.json.lock.old-7-a"]);
}

#[test]
fn the_file_is_private_and_changed_only_when_it_can_be_read() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("antigravity");
    let file = root.join("accounts.json");
    let now = SystemTime::now();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert!(read(&file, MOST).unwrap().is_empty());
    update(&file, MOST, now, |accounts| add(accounts, json!({ "name": "a" }))).unwrap();
    assert_eq!((mode(&root), mode(&file)), (0o700, 0o600));
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("{\n  \"about\": \"Deckhand's Antigravity accounts") && text.ends_with("\n}\n"), "{text}");

    // an older version left the folder open
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    // and a change that says it is none writes nothing
    update(&file, MOST, now, |accounts| !add(accounts, json!({ "name": "b" }))).unwrap();
    assert_eq!((mode(&root), fs::read_to_string(&file).unwrap()), (0o700, text));

    // a second change from this process while the first one takes long, on a slow disk
    let later = now + Duration::from_secs(3600);
    update(&file, MOST, now, |accounts| {
        assert!(matches!(update(&file, MOST, later, |_| true), Err(AccountsError::Lock(LockError::Held(Some(_))))));
        add(accounts, json!({ "name": "slow" }))
    })
    .unwrap();
    // what couldn't be read again isn't written
    let text = fs::read_to_string(&file).unwrap();
    let most = text.len();
    update(&file, most, now, |_| true).unwrap();
    assert!(update(&file, most, now, |accounts| add(accounts, json!({}))).is_err());
    let deep = (0..200).fold(json!(null), |inner, _| json!([inner]));
    assert!(matches!(update(&file, MOST, now, |accounts| add(accounts, deep.clone())), Err(AccountsError::Write(WriteError::Unreadable(_)))));
    assert_eq!(fs::read_to_string(&file).unwrap(), text);

    for text in ["", " \n", "[]", "{", "\"a\""] {
        fs::write(&file, text).unwrap();
        assert!(matches!(update(&file, MOST, now, |_| panic!("it can't be read")), Err(AccountsError::NotAnObject)), "{text}");
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }
    fs::write(&file, " ".repeat(MOST + 1)).unwrap();
    assert!(matches!(update(&file, MOST, now, |_| true), Err(AccountsError::Read(_))));
    // The lock changed hands while the caller considered the change.
    fs::write(&file, &text).unwrap();
    let lock = root.join("accounts.json.lock");
    let lost = update(&file, MOST, now, |accounts| {
        fs::remove_file(&lock).unwrap();
        fs::write(&lock, "{}").unwrap();
        add(accounts, json!({"name":"lost"}))
    });
    assert!(matches!(lost, Err(AccountsError::Lock(LockError::Held(_)))));
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
    assert_eq!(fs::read_to_string(&lock).unwrap(), "{}");
    fs::remove_file(lock).unwrap();
    assert!(!root.join("accounts.json.lock").exists());
}
