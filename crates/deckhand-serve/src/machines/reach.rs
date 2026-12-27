//! Start a receiver after reboot without choosing a version or changing a user's login settings on macOS.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use crate::launch::{
    system::{Manager, System},
    systemd::{self, ACCEPT_LINKS, Linger},
};
use deckhand_files::{
    read::read_own,
    write::{Lasts, write_atomic},
};

/// Tells both desks what to do, without passing on output from a program of the system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Ready,
    LoginOff,
    LingerOff,
    NoUnit,
    Off,
}
impl Reach {
    pub fn warning(self) -> Option<&'static str> {
        match self {
            Self::Ready | Self::Off => None,
            Self::LoginOff => Some("Turn on Start at login on the Mac. Until then it is reachable only while Deckhand runs there."),
            Self::LingerOff => Some("To stay reachable after logout or reboot, run loginctl enable-linger there."),
            Self::NoUnit => Some("Deckhand could not arrange startup after reboot. Check the systemd user service there."),
        }
    }
}

/// Only this account's installed copy can have a login agent. Never install or enable one here.
pub fn starts_at_login(system: &System, data: &Path) -> bool {
    starts_until(system, data, &|| false)
}
fn starts_until(system: &System, data: &Path, stop: &dyn Fn() -> bool) -> bool {
    let Manager::Launchd { launchctl } = &system.manager else { return false };
    let Ok((home, _)) = system.own(data) else { return false };
    let path = home.join("Library/LaunchAgents/dev.deckhand.v2.login.plist");
    if !matches!(read_own(&path, 64 << 10), Ok(Some(bytes)) if !bytes.is_empty()) {
        return false;
    }
    let name = format!("gui/{}/dev.deckhand.v2.login", rustix::process::getuid());
    system.ask_until(launchctl, &["print".as_ref(), name.as_ref()], Instant::now() + Duration::from_secs(1), stop).is_ok()
}

/// Run on a worker after the setting commits, and on each startup. Repeating a half-finished change repairs it.
pub fn configure(system: &System, data: &Path, accepts: bool) -> Reach {
    configure_until(system, data, accepts, &|| false)
}
pub(super) fn configure_until(system: &System, data: &Path, accepts: bool, stop: &dyn Fn() -> bool) -> Reach {
    let Manager::Systemd { systemctl, loginctl, .. } = &system.manager else {
        return if !accepts {
            Reach::Off
        } else if starts_until(system, data, stop) {
            Reach::Ready
        } else {
            Reach::LoginOff
        };
    };
    let Ok((home, run)) = system.own(data) else { return Reach::NoUnit };
    let path = systemd::unit_path(system, home);
    let Ok(mut unit) = systemd::text_for(&run, data) else { return Reach::NoUnit };
    let Ok(Some(old)) = read_own(&path, 64 << 10) else { return Reach::NoUnit };
    let had = old.strip_suffix(ACCEPT_LINKS.as_bytes());
    if had.unwrap_or(&old) != unit.as_bytes() {
        return Reach::NoUnit;
    }
    if !accepts && had.is_none() {
        return Reach::Off;
    }
    let until = Instant::now() + Duration::from_secs(20);
    let ask = |args: &[&str]| systemd::systemctl_until(system, systemctl, args, until, stop).is_ok();
    if !accepts && !ask(&["disable", system.names.unit]) {
        return Reach::NoUnit;
    }
    if accepts {
        unit.push_str(ACCEPT_LINKS);
    }
    if stop() {
        return Reach::Off;
    }
    if unit.as_bytes() != old && write_atomic(&path, unit.as_bytes(), 0o644, Lasts::Crash).is_err() {
        return Reach::NoUnit;
    }
    if !ask(&["daemon-reload"]) {
        return Reach::NoUnit;
    }
    if !accepts {
        return Reach::Off;
    }
    if !ask(&["enable", system.names.unit]) {
        return Reach::NoUnit;
    }
    if matches!(systemd::enable_linger_until(system, loginctl, until, stop).0, Linger::On) { Reach::Ready } else { Reach::LingerOff }
}
