//! macOS: a program that is started as a job of launchd's, and is the job itself. So it isn't in the app's group of
//! programs, which end with the app, and launchd tells it to end when the user logs out.
//!
//! A job that has ended stays in launchd's list until somebody takes it out. So each start has a label of its own, which says
//! for which runtime folder it is, and the next launch there takes out those that have ended.

use std::ffi::OsStr;
use std::fs::File;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use deckhand_release::Digest;

use super::system::System;
use super::{Now, login};

/// This user's jobs in the login at the screen.
pub(super) fn domain() -> String {
    format!("gui/{}", rustix::process::getuid())
}

/// What the labels of all jobs begin with that a launch for this runtime folder starts: `prefix` is a name of
/// [`super::system::Names`].
pub fn family(prefix: &str, run: &Path) -> String {
    let digest = Digest::of(run.as_os_str().as_bytes()).expect("reading from memory doesn't fail");
    format!("{prefix}{}.", &digest.sha256()[..8])
}

/// The labels in `launchctl list` that belong to one of the families and whose program has ended. Each line is the program's
/// number, or `-`, how the last one ended, and the label.
pub fn ended<'a>(list: &'a str, families: &[String]) -> Vec<&'a str> {
    let of_a_line = |line: &'a str| {
        let mut words = line.split('\t');
        let (Some("-"), Some(_), Some(label), None) = (words.next(), words.next(), words.next(), words.next()) else { return None };
        families.iter().any(|family| label.starts_with(family)).then_some(label)
    };
    list.lines().filter_map(of_a_line).collect()
}

/// The property list of a job. An error: what is wrong with a path.
pub fn property_list(label: &str, program: &Path, arguments: &[&OsStr], log: &Path) -> Result<String, String> {
    let text = |value: &OsStr| -> Result<String, String> {
        let plain = value.to_str().filter(|text| !text.contains(char::is_control)).ok_or_else(|| format!("{} can't be written in a property list", value.display()))?;
        Ok(format!("<string>{}</string>", plain.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")))
    };
    let words = std::iter::once(program.as_os_str()).chain(arguments.iter().copied()).map(text).collect::<Result<String, _>>()?;
    let (label, log) = (text(label.as_ref())?, text(log.as_os_str())?);
    // AbandonProcessGroup: an upgrade of the holder that fails leaves its keeper, which goes on when the job is over
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key>{label}
  <key>ProgramArguments</key><array>{words}</array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><false/>
  <key>AbandonProcessGroup</key><true/>
  <key>ProcessType</key><string>Interactive</string>
  <key>LimitLoadToSessionType</key><string>Aqua</string>
  <key>Umask</key><integer>63</integer>
  <key>StandardInPath</key><string>/dev/null</string>
  <key>StandardOutPath</key>{log}
  <key>StandardErrorPath</key>{log}
</dict></plist>
"#
    ))
}

const LIST: &str = "job-";

/// Takes away what launchers left that were killed: their property lists, and their jobs once they have ended. Only one
/// launcher at a time is in this folder, so whatever is there is nobody's.
pub(super) fn clean_up(system: &System, launchctl: &Path, run: &Path, place: &Path, until: Instant) {
    for entry in std::fs::read_dir(place).into_iter().flatten().flatten() {
        if entry.file_name().as_bytes().starts_with(LIST.as_bytes()) {
            let _ = std::fs::remove_file(entry.path()); // (it is in nobody's way)
        }
    }
    // Without the list nothing is taken out: the jobs that are over cost next to nothing
    let Ok(list) = system.ask(launchctl, &["list".as_ref()], until) else { return };
    for label in ended(&list, &[system.names.holder_jobs, system.names.core_jobs].map(|prefix| family(prefix, run))) {
        let _ = take_out(system, launchctl, label);
    }
}

/// Ends the job's program, if it runs, and forgets the job.
pub(super) fn take_out(system: &System, launchctl: &Path, label: &str) -> Result<String, String> {
    // (what was begun is ended, also when the launch has no time left)
    system.ask(launchctl, &["bootout".as_ref(), format!("{}/{label}", domain()).as_ref()], Instant::now() + Duration::from_secs(2))
}

pub(super) enum Refused {
    /// Nothing that is started from here would be of any use.
    LoginEnded(String),
    /// It can still be started directly.
    Other(String),
}

/// Starts it as a job. If launchd refuses, no such job is left.
pub(super) fn start(system: &System, launchctl: &Path, label: &str, list: &str, place: &Path, until: Instant) -> Result<(), Refused> {
    let path = place.join(format!("{LIST}{label}.plist"));
    let write = || File::options().write(true).create_new(true).mode(0o600).open(&path)?.write_all(list.as_bytes());
    let started = write().map_err(|e| format!("{}: {e}", path.display())).and_then(|()| system.ask(launchctl, &["bootstrap".as_ref(), domain().as_ref(), path.as_ref()], until));
    let _ = std::fs::remove_file(&path); // (else the next launch does)
    let Err(why) = started else { return Ok(()) };
    // one that only took too long may have started it all the same
    let _ = take_out(system, launchctl, label);
    Err(if login::was_refused_for_it(&why, login::own()) { Refused::LoginEnded(why) } else { Refused::Other(why) })
}

pub(super) fn now(system: &System, launchctl: &Path, label: &str, until: Instant) -> Now {
    let Ok(said) = system.ask(launchctl, &["list".as_ref(), label.as_ref()], until) else { return Now::Unknown };
    let value = |name: &str| said.lines().find_map(|line| line.trim().strip_prefix(&format!("\"{name}\" = "))?.strip_suffix(';')?.parse().ok());
    match (value("PID"), value("LastExitStatus").map(<ExitStatus as ExitStatusExt>::from_raw)) {
        (Some(pid), _) => Now::Runs(pid),
        (None, Some(status)) => Now::Ended { code: status.code(), how: status.to_string() },
        _ => Now::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::super::system::V2;
    use super::*;

    #[test]
    fn only_ended_jobs_of_this_folder_are_taken_out() {
        let run = Path::new("/r");
        let families = [V2.holder_jobs, V2.core_jobs].map(|prefix| family(prefix, run));
        let [holder, core] = &families;
        let elsewhere = family(V2.core_jobs, Path::new("/r2"));
        assert!(holder.starts_with("dev.deckhand.v2.hold.") && core.starts_with("dev.deckhand.v2.core.") && *core != elsewhere);
        let list = format!(
            "PID\tStatus\tLabel\n-\t0\t{holder}1\n-\t-9\t{core}2\n512\t0\t{core}3\n-\t0\t{elsewhere}4\n\
             -\t0\tdev.deckhand.hold.9.17\n-\t0\tdev.deckhand.core.9.17\n-\t0\tdev.deckhand.v2.core.x\n-\t0\tcom.apple.x\n-\t0\tx{core}5\n-\t{core}6\n-\t0\t{core}7\tx\n"
        );
        assert_eq!(ended(&list, &families), [format!("{holder}1"), format!("{core}2")]);
    }

    /// However a runtime folder is called, no family of v2's has a job of v1's in it: those are `<prefix><pid>.<ns>`.
    #[test]
    fn no_job_of_the_first_version_can_ever_be_taken_out() {
        let v1 = ["dev.deckhand.core.", "dev.deckhand.hold."];
        for n in 0..500 {
            let families = [V2.holder_jobs, V2.core_jobs].map(|prefix| family(prefix, Path::new(&format!("/run/{n}"))));
            for family in &families {
                assert!(v1.iter().all(|v1| !family.starts_with(v1) && !v1.starts_with(family.as_str())), "{family}");
            }
            let list: String = v1.iter().flat_map(|v1| [format!("-\t0\t{v1}{n}.1790000000000000000\n"), format!("-\t0\t{v1}v2.{n}\n")]).collect();
            assert_eq!(ended(&list, &families), <[&str; 0]>::default());
        }
    }

    #[test]
    fn a_path_is_written_as_it_is_or_not_at_all() {
        let strange = "/a b/\"q\" 'x' <&>%$é/日本";
        let list = property_list("a.label", Path::new(strange), &["hold".as_ref(), "--run".as_ref(), strange.as_ref()], Path::new("/log")).unwrap();
        let written = "<string>/a b/\"q\" 'x' &lt;&amp;&gt;%$é/日本</string>";
        assert!(list.contains(&format!("<array>{written}<string>hold</string><string>--run</string>{written}</array>")), "{list}");
        for bad in [OsStr::from_bytes(b"/a\xffb"), "/a\nb".as_ref(), "/a\x01b".as_ref()] {
            assert!(property_list("l", Path::new(bad), &[], Path::new("/log")).is_err(), "{bad:?}");
            assert!(property_list("l", Path::new("/x"), &[bad], Path::new("/log")).is_err());
            assert!(property_list("l", Path::new("/x"), &[], Path::new(bad)).is_err());
        }
    }

    /// As the system itself reads it.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_reads_the_property_list_as_it_was_meant() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("job.plist");
        let strange = "/a b/\"q\" 'x' <&>%$é/日本";
        std::fs::write(&path, property_list("a.label", Path::new(strange), &["--run".as_ref(), strange.as_ref()], Path::new(strange)).unwrap()).unwrap();
        let said = std::process::Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-"]).arg(&path).output().unwrap();
        let read: serde_json::Value = serde_json::from_slice(&said.stdout).unwrap();
        let wanted = serde_json::json!({
            "Label": "a.label", "ProgramArguments": [strange, "--run", strange], "RunAtLoad": true, "KeepAlive": false, "AbandonProcessGroup": true,
            "ProcessType": "Interactive", "LimitLoadToSessionType": "Aqua", "Umask": 0o77, "StandardInPath": "/dev/null", "StandardOutPath": strange, "StandardErrorPath": strange,
        });
        assert_eq!(read, wanted);
    }
}
