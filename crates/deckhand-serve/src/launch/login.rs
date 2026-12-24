//! Logins on macOS. A process stays in the login that it was started in. One that outlives a logout goes on in a login that
//! has ended: all that it starts there finds no accounts, no DNS and no Metal compiler. A core or a holder from there is of no
//! use to the login that the user is in now.
//!
//! **Another login isn't one that has ended.** One over SSH is another one too, and so is a `tmux` that was started from
//! there. So only this counts: we are in the login at the screen, the other one was at the screen too, and it is another one.
//! A user has one of those at a time. Whatever isn't known counts as no, and the process is left alone.

#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

use deckhand_trust::AuditToken;

use super::system::System;

/// The login of a process, in the kernel's words an audit session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Login {
    pub number: u32,
    /// With graphics, and not from afar. `None`: the kernel doesn't say, as of a login that nobody is in any more.
    pub at_the_screen: Option<bool>,
}

/// No process is in either of these.
const NOBODYS: [u32; 2] = [0, u32::MAX];

/// Whether `other` has ended. `at_the_screen_now`: the login that launchd says is there now, if it does.
pub fn has_ended(own: Login, at_the_screen_now: Option<u32>, other: Login) -> bool {
    let we_are_there = own.at_the_screen == Some(true) && at_the_screen_now == Some(own.number);
    we_are_there && other.at_the_screen == Some(true) && other.number != own.number && ![own.number, other.number].iter().any(|number| NOBODYS.contains(number))
}

/// launchd refuses everybody who is in a login that has ended, with this error. From a login over SSH it says nothing of the
/// kind.
pub(super) fn was_refused_for_it(why: &str, own: Login) -> bool {
    own.at_the_screen == Some(true) && (why.contains("Reentrancy avoided") || why.contains("failed: 141:"))
}

/// Of `launchctl print gui/<user>`: which login that is.
#[cfg(any(target_os = "macos", test))]
pub(super) fn number_in(said: &str) -> Option<u32> {
    let (_, after) = said.split_once("security context")?.1.split_once("asid = ")?;
    let digits = after.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok().filter(|number| !NOBODYS.contains(number))
}

/// [`System::is_left_over`], as it is.
#[cfg(target_os = "macos")]
pub(super) fn is_left_over(system: &System, peer: &AuditToken) -> bool {
    let (own, other) = (own(), of(peer.val[6]));
    // launchd is only asked if it makes a difference
    if !has_ended(own, Some(own.number), other) {
        return false;
    }
    let super::system::Manager::Launchd { launchctl } = &system.manager else { return false };
    let domain = super::launchd::domain();
    let now = system.ask(launchctl, &["print".as_ref(), domain.as_ref()], Instant::now() + Duration::from_secs(5));
    has_ended(own, now.ok().and_then(|said| number_in(&said)), other)
}
#[cfg(not(target_os = "macos"))]
pub(super) fn is_left_over(_: &System, _: &AuditToken) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn own() -> Login {
    Login::default()
}
#[cfg(target_os = "macos")]
pub(super) use kernel::of;
#[cfg(target_os = "macos")]
pub use kernel::own;

#[cfg(target_os = "macos")]
mod kernel {
    use super::Login;

    /// `auditinfo_addr_t` of `bsm/audit.h`.
    #[repr(C)]
    #[derive(Default)]
    struct AuditInfo {
        user: u32,
        masks: [u32; 2],
        terminal: [u32; 6],
        session: i32,
        flags: u64,
    }
    const _: () = assert!(size_of::<AuditInfo>() == 48 && std::mem::offset_of!(AuditInfo, session) == 36);

    unsafe extern "C" {
        fn getaudit_addr(info: *mut AuditInfo, length: i32) -> i32;
        fn auditon(command: i32, data: *mut AuditInfo, length: i32) -> i32;
    }
    /// `A_GETSINFO_ADDR`: of the session that the struct names. Anybody may ask that.
    const OF_A_SESSION: i32 = 32;
    /// `AU_SESSION_FLAG_HAS_GRAPHIC_ACCESS`, and `AU_SESSION_FLAG_IS_REMOTE`.
    const HAS_GRAPHICS: u64 = 0x10;
    const IS_REMOTE: u64 = 0x1000;

    pub(super) fn is_at_the_screen(flags: u64) -> bool {
        flags & HAS_GRAPHICS != 0 && flags & IS_REMOTE == 0
    }
    fn login(info: &AuditInfo) -> Login {
        Login { number: info.session as u32, at_the_screen: Some(is_at_the_screen(info.flags)) }
    }

    /// The one that this process is in.
    pub fn own() -> Login {
        let mut info = AuditInfo::default();
        // SAFETY: it is writable, and of the size that is said.
        let error = unsafe { getaudit_addr(&mut info, size_of::<AuditInfo>() as i32) };
        if error == 0 { login(&info) } else { Login::default() }
    }

    pub(in crate::launch) fn of(number: u32) -> Login {
        let mut info = AuditInfo { session: number as i32, ..Default::default() };
        // SAFETY: it is writable, and of the size that is said.
        let error = unsafe { auditon(OF_A_SESSION, &mut info, size_of::<AuditInfo>() as i32) };
        if error == 0 && info.session as u32 == number { login(&info) } else { Login { number, at_the_screen: None } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Option<bool> = Some(true);
    const AFAR: Option<bool> = Some(false);

    #[test]
    fn only_a_login_at_the_screen_before_this_one_has_ended() {
        let own = Login { number: 100, at_the_screen: SCREEN };
        for (own, now, other, number, ended, why) in [
            (own, Some(100), SCREEN, 90, true, "it was at the screen, and we are there now"),
            (own, Some(100), SCREEN, 100, false, "it is ours"),
            (own, Some(100), AFAR, 90, false, "it is over SSH, and may live"),
            (own, Some(100), None, 90, false, "nobody knows what it was"),
            (own, Some(90), SCREEN, 90, false, "it is we who are in one that has ended"),
            (own, None, SCREEN, 90, false, "launchd doesn't say which one is there"),
            (Login { at_the_screen: AFAR, ..own }, Some(100), SCREEN, 90, false, "we came over SSH"),
            (Login { at_the_screen: None, ..own }, Some(100), SCREEN, 90, false, "we don't know where we are"),
            (own, Some(100), SCREEN, 0, false, "no login"),
            (own, Some(100), SCREEN, u32::MAX, false, "no login"),
            (Login { number: 0, ..own }, Some(0), SCREEN, 90, false, "no login of ours"),
        ] {
            assert_eq!(has_ended(own, now, Login { number, at_the_screen: other }), ended, "{why}");
        }
    }

    #[test]
    fn a_login_that_has_ended_is_told_by_launchds_refusal() {
        let refusal = "launchctl failed (141): Bootstrap failed: 141: Reentrancy avoided";
        let own = |at_the_screen| Login { number: 5, at_the_screen };
        assert!(was_refused_for_it(refusal, own(SCREEN)));
        assert!(!was_refused_for_it(refusal, own(AFAR)) && !was_refused_for_it(refusal, own(None)), "then it can be another reason");
        assert!(!was_refused_for_it("launchctl failed (5): Bootstrap failed: 5: Input/output error", own(SCREEN)));
    }

    #[test]
    fn the_number_is_read_where_launchd_says_it() {
        let said = "gui/501 = {\n\ttype = login\n\tasid = 7\n\n\tsecurity context = {\n\t\tuid = 501\n\t\tasid = 100023\n\t}\n}";
        assert_eq!(number_in(said), Some(100_023));
        for nothing in ["", "asid = 5", "security context = { uid = 5 }", "security context = { asid = 0 }", "security context = { asid = 4294967295 }", "security context = { asid = x }"] {
            assert_eq!(number_in(nothing), None, "{nothing}");
        }
    }

    /// Flags as macOS has them: at the screen, by screen sharing, over SSH, and none.
    #[cfg(target_os = "macos")]
    #[test]
    fn at_the_screen_is_with_graphics_and_not_from_afar() {
        assert_eq!([0x6030, 0x7030, 0x0020, 0].map(kernel::is_at_the_screen), [true, false, false, false]);
    }

    /// Whatever login this test runs in: the kernel answers, and the same in both ways.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_kernel_says_which_login_this_is() {
        let own = own();
        assert!(!NOBODYS.contains(&own.number) && own.at_the_screen.is_some(), "{own:?}");
        assert_eq!(deckhand_trust::kernel::self_token().unwrap().val[6], own.number);
        assert_eq!(of(own.number), own);
        assert_eq!(of(0x7fff_fff0).at_the_screen, None, "there is no such login");
        let system = System::here();
        assert!(!is_left_over(&system, &deckhand_trust::kernel::self_token().unwrap()), "it is our own");
        // (launchd is only asked, and only at the screen has it an answer)
        let said = system.ask("/bin/launchctl".as_ref(), &["print".as_ref(), super::super::launchd::domain().as_ref()], Instant::now() + Duration::from_secs(5));
        assert!(own.at_the_screen != SCREEN || number_in(&said.clone().unwrap()) == Some(own.number), "{own:?} {said:?}");
    }
}
