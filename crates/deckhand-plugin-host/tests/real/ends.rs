//! When the core is gone, so is the host. Whatever it is doing.

use std::{os::unix::net::UnixListener, time::Duration};

use serde_json::{Value, json};

use crate::rig::{Core, Host, done, later, settings, worker};

const AT_ONCE: Duration = Duration::from_secs(1);

/// The core's end closes, which is all that is left of one that was killed.
#[track_caller]
fn dies(mut host: Host) {
    assert_eq!(host.ends_within(Duration::ZERO), None, "it runs until then");
    host.stdin = None;
    assert!(host.ends_within(AT_ONCE).is_some_and(|status| status.success()));
}
/// It may work for ever.
fn busy(source: &str) -> Value {
    worker(source, json!({ "actions": [{ "id": "a", "title": "A" }], "budget": { "memory_bytes": 16 << 20, "steps": 1_u64 << 50, "time_ms": 3_600_000 } }))
}

#[test]
fn it_dies_with_the_core_whatever_it_is_doing() {
    // It has nothing to do.
    let core = Core::new(&[]);
    let mut host = Host::start(&core, &[busy("deck.log('loaded')")]);
    host.says("loaded");
    dies(host);

    // It is loaded.
    let core = Core::new(&[]);
    let mut host = Host::start(&core, &[busy("deck.log('loads'); for (;;);")]);
    host.says("loads");
    dies(host);

    // It is in an endless loop.
    let mut core = Core::new(&[]);
    let mut host = Host::start(&core, &[busy("deck.action('a', () => { deck.log('works'); for (;;); }); deck.log('loaded')")]);
    host.says("loaded");
    core.action("a");
    host.says("works");
    dies(host);

    // It waits for the user.
    let mut core = Core::new(&["display"]);
    core.plans("plugin.prompt", later());
    let host = Host::start(&core, &[busy("await deck.ui.input('Name?')")]);
    core.runs("plugin.prompt");
    dies(host);

    // It says hello, and nobody answers.
    let folder = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
    let socket = folder.path().join("core.sock");
    let silent = UnixListener::bind(&socket).unwrap();
    let host = Host::given(&settings(&socket, &[busy("0")]));
    let _link = silent.accept().unwrap();
    dies(host);
}

/// More than a pipe holds. No worker waits until somebody reads it either.
#[test]
fn nobody_has_to_read_its_log() {
    let mut core = Core::new(&[]);
    core.plans("plugin.store", done(json!({ "values": {} })));
    let logs = busy("deck.action('a', async () => { for (let i = 0; i < 60; i++) deck.log('x'.repeat(4000)); await deck.store.get() })");
    let host = Host::that_nobody_reads(&settings(&core.socket(), &[logs]));
    core.lets_in();
    // (each time a quarter of a megabyte, and what may wait is four)
    for _ in 0..20 {
        core.action("a");
        core.runs("plugin.store");
    }
    dies(host);
}

#[test]
fn settings_that_never_come_whole_are_no_settings() {
    let whole = settings("/tmp/nowhere/core.sock".as_ref(), &[busy("0")]);
    for cut in [0, 3, 4, whole.len() - 1] {
        let mut host = Host::given(&whole[..cut]);
        assert_eq!(host.ends_within(Duration::from_millis(50)), None, "more may come");
        host.stdin = None;
        let (status, logged) = host.ended();
        assert_eq!((status.code(), logged.len()), (Some(2), 1), "{logged:?}");
    }
}

/// Then there is nothing left to wait for.
#[test]
fn it_ends_with_its_last_worker() {
    let (status, _) = Host::given(&settings("/tmp/nowhere/core.sock".as_ref(), &[])).ended();
    assert!(status.success());
    let (status, logged) = Host::given(&settings("/tmp/nowhere/core.sock".as_ref(), &[busy("0"), busy("1")])).ended();
    assert!(status.success() && logged.len() == 2 && logged.iter().all(|line| line.starts_with("[notes] its worker has ended: cannot connect")), "{logged:?}");
}
