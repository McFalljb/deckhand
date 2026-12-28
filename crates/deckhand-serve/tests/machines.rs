//! Pairing over a single local SSH stand-in. No user's home, network, shell configuration or manager is involved.

use deckhand_core::machines::{PairCommit, PairOffer, PublicKey};
use deckhand_os::places::{self, Account};
use deckhand_protocol::{id::MachineId, text::Line, version::PROTOCOL};
use deckhand_serve::{
    launch::system::{Manager, System},
    machines::{
        self, Edge, Failure, Hub, Identity,
        reach::{self, Reach},
        ssh::Ssh,
    },
};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

fn tool(path: &Path, script: &str) -> PathBuf {
    fs::write(path, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    path.into()
}
fn system(home: &Path, manager: Manager) -> System {
    System { account: Some(Account { home: home.into(), name: "test".into(), shell: "/bin/sh".into() }), manager, ..System::here() }
}
fn fake(home: &Path, script: &str) -> PathBuf {
    tool(
        &home.join("ssh"),
        &format!(
            r#"export HOME=${{0%/*}}
while test "$1" = -o; do echo "$2" >>"$HOME/options"; shift 2; done
test "$1" = -- && test "$#" = 3 || exit 1
echo "$2" >"$HOME/target"
{script}"#
        ),
    )
}
fn identity(n: u8) -> Identity {
    Identity { machine: MachineId([n; 8]), key: PublicKey([n; 32]) }
}

#[test]
fn ssh_only_accepts_a_single_destination_and_never_discloses_diagnostics() {
    let home = tempfile::tempdir().unwrap();
    let leaked = concat!("untrusted-", "diagnostic");
    let program = fake(home.path(), &format!("echo 'Permission denied: {leaked}' >&2; exit 255"));
    for bad in
        ["-F", "-oProxyCommand=bad", "ssh -F config", "a@-o", "ssh://a@host:22/", "[::1]:22", "host:port", "a:b@host", "a@b@c", "host;touch", "host$(id)", "x\ny", "x|x", "a@b -o ProxyCommand=bad"]
    {
        assert!(matches!(Ssh::open(&program, bad), Err(Failure::Target)), "{bad}");
    }
    assert!(!home.path().join("target").exists());
    for (raw, want) in [("ssh a@example.invalid", "a@example.invalid"), ("ssh://example.invalid/", "example.invalid"), ("a@::1", "a@::1")] {
        let failure = Ssh::open(&program, raw).unwrap().look().unwrap_err();
        assert_eq!(failure, Failure::Login);
        assert!(!format!("{failure:?} {:?}", failure.problem()).contains(leaked));
        assert_eq!(fs::read_to_string(home.path().join("target")).unwrap().trim(), want);
    }
    let pinned = fs::read_to_string(home.path().join("options")).unwrap();
    for pin in
        ["BatchMode=yes", "StrictHostKeyChecking=yes", "ControlPath=none", "Tunnel=no", "UpdateHostKeys=no", "ForwardAgent=no", "PermitLocalCommand=no", "ClearAllForwardings=yes", "RequestTTY=no"]
    {
        assert!(pinned.lines().any(|s| s == pin));
    }
}

struct Here {
    reserved: Option<Identity>,
    committed: bool,
    cut: bool,
}
impl Hub for Here {
    fn current(&self) -> Result<(), Failure> {
        if self.cut { Err(Failure::Cancelled) } else { Ok(()) }
    }
    fn reserve(&mut self, peer: Identity) -> Result<PairOffer, Failure> {
        self.reserved = Some(peer);
        let own = identity(1);
        Ok(PairOffer {
            initiator_machine: own.machine,
            initiator_key: own.key,
            initiator_attempt: 1,
            initiator_name: Line::cleaned("local"),
            initiator_addresses: vec![],
            initiator_os: Line::cleaned("linux"),
            initiator_arch: Line::cleaned("x86_64"),
            initiator_version: None,
            initiator_managed: true,
            initiator_runs_without_login: Some(true),
        })
    }
    fn commit(&mut self, _: PairCommit) -> Result<(), Failure> {
        self.committed = true;
        Ok(())
    }
}
struct Probe(bool);
impl Edge for Probe {
    fn public(&self) -> [u8; 32] {
        identity(1).key.0
    }
    fn addresses(&self) -> Vec<std::net::SocketAddr> {
        vec![]
    }
    fn direct(&self, peer: Identity, addresses: &[std::net::SocketAddr], until: std::time::Instant, stop: &dyn Fn() -> bool) -> bool {
        assert!(!stop() && until > std::time::Instant::now());
        assert_eq!(peer, identity(2));
        assert_eq!(addresses, ["127.0.0.1:7434".parse::<std::net::SocketAddr>().unwrap()]);
        self.0
    }
}
fn answer(key: PublicKey) -> String {
    let commit = PairCommit {
        initiator_attempt: 1,
        responder_attempt: 4,
        responder_machine: identity(2).machine,
        responder_key: key,
        responder_name: Line::cleaned("remote"),
        responder_addresses: vec![Line::cleaned("127.0.0.1:7434")],
        responder_os: Line::cleaned("linux"),
        responder_arch: Line::cleaned("x86_64"),
        responder_version: None,
        responder_managed: true,
        responder_runs_without_login: Some(true),
        responder_removal_rev: 0,
    };
    json!({"protocol":PROTOCOL,"commit":commit}).to_string()
}
#[test]
fn refuses_self_before_mutation_and_pins_commit_to_the_probe() {
    let home = tempfile::tempdir().unwrap();
    for (remote, key, cut, want) in [
        (identity(1), 2, false, Err(Failure::Identity)),
        (Identity { key: identity(1).key, ..identity(2) }, 2, false, Err(Failure::Identity)),
        (identity(2), 2, true, Err(Failure::Cancelled)),
        (identity(2), 3, false, Err(Failure::Identity)),
        (identity(2), 2, false, Err(Failure::Direct)),
    ] {
        let program = fake(
            home.path(),
            &format!(
                r#"echo 'deckhand Linux x86_64'
echo '{}'
echo installed
read -r go
echo "$go" >"$HOME/mutated"
echo '{}'
read -r offer
echo '{}'
read -r confirmation
echo true"#,
                json!(remote),
                json!(remote),
                answer(identity(key).key)
            ),
        );
        let mut hub = Here { reserved: None, committed: false, cut };
        let mut ssh = Ssh::open(&program, "example.invalid").unwrap();
        let got = machines::pair(&mut ssh, &mut hub, identity(1), None, &Probe(false), |_| panic!("no copy"));
        assert_eq!(got, want);
        if remote.key == identity(1).key {
            assert_eq!(hub.reserved, None);
        }
        assert_eq!(home.path().join("mutated").exists(), remote == identity(2) && !cut);
        assert_eq!(hub.committed, want == Err(Failure::Direct));
    }
}

#[test]
fn start_at_login_needs_the_users_agent_and_a_loaded_job() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let data = places::folders(home).unwrap().data;
    let launchctl = tool(&home.join("launchctl"), r#"test "$1" = print; test -e "$HOME/loaded""#);
    let system = system(home, Manager::Launchd { launchctl });
    let plist = home.join("Library/LaunchAgents/dev.deckhand.v2.login.plist");
    assert_eq!(reach::configure(&system, &data, true), Reach::LoginOff);
    assert!(!plist.exists());
    fs::create_dir_all(plist.parent().unwrap()).unwrap();
    fs::write(&plist, "plist").unwrap();
    assert!(!reach::starts_at_login(&system, &data));
    fs::write(home.join("loaded"), []).unwrap();
    assert!(reach::starts_at_login(&system, &data));
    assert_eq!(reach::configure(&system, &data, false), Reach::Off);
    assert_eq!(fs::read_to_string(plist).unwrap(), "plist");
}

#[cfg(target_os = "linux")]
#[test]
fn receiving_survives_reinstall_and_boot_follows_use_previous() {
    use deckhand_serve::{launch, versions};
    use std::{
        os::unix::net::UnixListener,
        time::{Duration, Instant},
    };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let places::Folders { data, run } = places::folders(home).unwrap();
    let ctl = tool(
        &home.join("systemctl"),
        &format!(
            r#"echo "$*" >>"$HOME/calls"
case "$3" in
start) ln -s "$HOME/answer" "$HOME/.local/state/deckhand/run/v2/core.sock" ;;
show) echo ActiveState=active; echo MainPID={} ;;
esac"#,
            std::process::id()
        ),
    );
    let loginctl = tool(&home.join("loginctl"), r#"if test -f "$HOME/linger"; then echo Linger=yes; else echo Linger=no; fi"#);
    let system = system(home, Manager::Systemd { systemctl: ctl, systemd_run: home.join("missing"), loginctl });
    for name in ["pi", "claude-code", "copilot"] {
        fs::create_dir(home.join(name)).unwrap();
        fs::write(home.join(name).join("entry"), name).unwrap();
    }
    for name in [places::CORE, places::HOLDER, "deckhand", "deckhand-plugin-host"] {
        tool(&home.join(name), "exit 1");
    }
    let unit = home.join(".config/systemd/user").join(system.names.unit);
    let install = || versions::install(&system, &data, &home.join(places::CORE)).unwrap();
    let original = install();
    let ordinary = fs::read_to_string(&unit).unwrap();
    assert!(!ordinary.contains("[Install]"));
    assert!(!fs::read_to_string(home.join("calls")).unwrap().contains("enable"));
    tool(&home.join(places::CORE), "exit 2");
    let trial = install();
    assert_ne!(original.version, trial.version);
    versions::use_previous(&data, Some(&trial.version)).unwrap();
    let cores = places::Cores::of(&data);
    let before = cores.choice().unwrap().unwrap();
    assert_eq!(before.current, original.version);
    assert_eq!(before.turned_away.as_ref(), Some(&trial.version));
    assert_eq!(reach::configure(&system, &data, true), Reach::LingerOff);
    fs::write(home.join("linger"), []).unwrap();
    assert_eq!(reach::configure(&system, &data, true), Reach::Ready);
    install();
    assert_eq!(cores.choice().unwrap(), Some(before));
    let boot = fs::read_to_string(&unit).unwrap();
    assert_eq!(boot, format!("{ordinary}\n[Install]\nWantedBy=default.target\n"));
    assert!(boot.contains("/v2/core/chosen/current/deckhand-core-serve\" serve --run"));
    assert!(fs::read_to_string(home.join("calls")).unwrap().contains("--no-ask-password enable "));
    let _answer = UnixListener::bind(home.join("answer")).unwrap();
    launch::launch(&system, &run, &data, false, Instant::now() + Duration::from_secs(2), &mut |_| {}).unwrap();
    assert!(fs::read_to_string(home.join("calls")).unwrap().contains("--no-ask-password start "));
    assert_eq!(reach::configure(&system, &data, false), Reach::Off);
    assert_eq!(fs::read_to_string(&unit).unwrap(), ordinary);
    fs::write(&unit, "not Deckhand's").unwrap();
    assert_eq!(reach::configure(&system, &data, true), Reach::NoUnit);
    assert_eq!(fs::read_to_string(&unit).unwrap(), "not Deckhand's");
}

#[cfg(target_os = "linux")]
#[test]
fn remote_install_retries_a_partial_copy_and_repair_never_reinstalls() {
    use deckhand_files::program::{GRACE, RunLimits, run};
    use deckhand_release::{Asset, Digest, Manifest, Offer, PrivateKey, Target, core_name};
    use machines::install::Package;
    use std::{process::Command, time::Duration};
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let data = places::folders(home).unwrap().data;
    // Change just the received copy, after the signed package has passed the hub's checks.
    tool(
        &home.join("head"),
        r#"if test -e "$HOME/short"; then exec /usr/bin/head -c 8; fi
/usr/bin/head "$@"
if test -e "$HOME/extra"; then printf x; fi"#,
    );
    tool(&home.join("tar"), r#"echo unpack >"$HOME/unpacked"; exec /usr/bin/tar "$@""#);
    let program = fake(home, r#"export PATH="$HOME:/usr/bin:/bin"; exec /bin/sh -c "$3""#);
    let version = "2.3.4".parse().unwrap();
    let target = Target::LinuxX86_64;
    let name = core_name(version, target);
    let top = name.strip_suffix(".tar.gz").unwrap();
    let folder = home.join(top);
    fs::create_dir(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    let peer = json!(identity(2));
    let ok = answer(identity(2).key);
    tool(
        &folder.join(places::CORE),
        &format!(
            r#"
case "$1" in
check) echo '{{"version":"2.3.4","target":"linux-x86_64"}}' ;;
install)
  test "$2" = --data
  if test -e "$HOME/interrupt"; then exit 1; fi
  dest="$3/v2/core/chosen/current"
  mkdir -p "$dest"; cp "$0" "$dest/deckhand-core-serve"
  echo '{peer}' >"$3/v2/machine.public"
  echo install >>"$HOME/actions" ;;
launch) test "$2" = --run; test "$4" = --data; echo launch >>"$HOME/actions" ;;
pair-hub)
  echo '{peer}'
  read -r offer
  echo '{ok}'
  read -r confirmation
  echo true ;;
*) exit 2 ;;
esac"#
        ),
    );
    let mut tar = Command::new("/usr/bin/tar");
    tar.env_clear().env("PATH", "/usr/bin:/bin").current_dir(home).args(["--format=gnu", "-czf", "-", top]);
    let out = run(tar, &[], RunLimits { time: Duration::from_secs(2), output: 1 << 20, grace: GRACE }, &|| false).unwrap();
    assert_eq!(out.code, 0);
    let bytes = &out.bytes;
    let key = PrivateKey::from_seed([5; 32]);
    let sig = key.sign(&Manifest { version, asset: Asset::Core(target), digest: Digest::of(bytes.as_slice()).unwrap() });
    let check = |version, bytes: &[u8]| Package::check(target, version, Offer { name: &name, bytes, sig: &sig }, &key.public());
    assert!(matches!(check("2.3.5".parse().unwrap(), bytes), Err(Failure::Package)));
    let mut changed = bytes.clone();
    changed[0] ^= 1;
    assert!(matches!(check(version, &changed), Err(Failure::Package)));
    let attempt = |pin| {
        let mut hub = Here { reserved: None, committed: false, cut: false };
        let mut ssh = Ssh::open(&program, "example.invalid").unwrap();
        machines::pair(&mut ssh, &mut hub, identity(1), pin, &Probe(true), |asked| {
            assert_eq!(asked, target);
            assert!(pin.is_none());
            check(version, bytes)
        })
    };
    for fault in ["short", "extra"] {
        fs::write(home.join(fault), []).unwrap();
        assert!(attempt(None).is_err());
        assert!(!home.join("unpacked").exists() && !home.join("actions").exists());
        assert!(!fs::read_dir(places::data_v2(&data)).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with(".pair.")));
        fs::remove_file(home.join(fault)).unwrap();
    }
    fs::write(home.join("interrupt"), []).unwrap();
    assert!(attempt(None).is_err());
    assert!(!home.join("actions").exists());
    fs::remove_file(home.join("interrupt")).unwrap();
    attempt(None).unwrap();
    attempt(Some(identity(2))).unwrap();
    assert_eq!(fs::read_to_string(home.join("actions")).unwrap(), "install\nlaunch\nlaunch\n");
    assert!(!fs::read_dir(places::data_v2(&data)).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with(".pair.")));
}
