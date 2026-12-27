//! Why a program didn't start, for whoever wanted it. Each says what to do.

use std::io::{Error, ErrorKind};

use deckhand_holder_wire::{message::Code, record::Step};
use deckhand_protocol::error::{ErrorCode, Refusal};

/// The holder is certain that it never ran.
pub fn failed(step: Step, errno: i32) -> Refusal {
    let kind = Error::from_raw_os_error(errno).kind();
    let what = match step {
        Step::Folder => "The folder that it starts in",
        Step::Log => "The file for what it prints",
        Step::Lock => "The file that says that it runs",
        Step::Program | Step::Prepare | Step::Time => "Its program",
    };
    let (code, why) = match (step, kind) {
        (Step::Time, _) => (ErrorCode::Busy, "It took too long to start, and was stopped before it ran.".into()),
        (Step::Prepare, _) => (ErrorCode::Busy, "The system has no room for another program just now.".into()),
        (Step::Lock, ErrorKind::WouldBlock) => (ErrorCode::AlreadyExists, "It runs already.".into()),
        (Step::Program, ErrorKind::ArgumentListTooLong) => (ErrorCode::TooLarge, "Its arguments and its environment are more than this system gives a program. Pass a long text in a file.".into()),
        (Step::Program, ErrorKind::NotFound | ErrorKind::NotADirectory) => (ErrorCode::NotFound, "Its program isn't there, or its first line names one that isn't.".into()),
        (_, ErrorKind::NotFound | ErrorKind::NotADirectory) => (ErrorCode::NotFound, format!("{what} isn't there.")),
        (_, ErrorKind::StorageFull) => (ErrorCode::DiskFull, format!("{what} can't be written: the disk is full.")),
        (Step::Program, kind) if kind != ErrorKind::PermissionDenied => (ErrorCode::WrongKind, "Its program is none that this system can run.".into()),
        _ => (ErrorCode::NoAccess, format!("{what} can't be used: the system doesn't let Deckhand.")),
    };
    Refusal::new(code, why)
}
/// Whether this can be the holder's answer to a start. (One of a newer holder may be. The others are to what it is asked of a child
/// that it has.)
pub fn is_of_a_start(code: Code) -> bool {
    !matches!(code, Code::NoChild | Code::Gap | Code::InputFull | Code::InputEnd | Code::Confirm)
}
/// The holder doesn't start it.
pub fn refused(code: Code) -> Refusal {
    match code {
        Code::NoRoom => Refusal::new(ErrorCode::QueueFull, "Deckhand holds as many programs of this kind as it can, and one that has ended counts until its tab or its record is closed."),
        Code::Launch => Refusal::new(ErrorCode::BadArguments, "It can't be started like that."),
        _ => Refusal::new(ErrorCode::CoreOutdated, "The part of Deckhand that holds the programs is older than the rest, and can't start this one."),
    }
}
/// The holder never heard of it, and never will.
pub fn never_arrived() -> Refusal {
    Refusal::new(ErrorCode::Busy, "The part of Deckhand that holds the programs went away just then, and it wasn't started.")
}
/// There is nobody who could start it now.
pub fn not_now(why: &str) -> Refusal {
    Refusal::new(ErrorCode::Busy, why)
}
