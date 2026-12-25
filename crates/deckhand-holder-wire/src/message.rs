//! The messages, both ways, and why one is refused. What can't be read costs that message, and at most the child
//! it was about; the link goes on.

use serde::{Serialize, de::DeserializeOwned};

use crate::frame::{Frame, Type};
use crate::launch::{Launch, Size, is_path};
use crate::limits::{MARK_MAX, SIGNAL_MAX, TEXT_MAX, end_of};
use crate::record::{ChildRecord, Front, HolderRecord, Supervision};
use crate::{ChildKey, Instance, Versions};

/// Why something was refused, by its number on the wire. A number is never changed or used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    // about the link or the holder: the key is 0
    /// The holder is too new for this core.
    Wire,
    /// The holder waits for a successor that was named, and this isn't it.
    Reserved,
    /// The upgrade didn't happen. The link goes on with all that was sent on it.
    Upgrade,
    /// The same, and it can work in a moment: a child is being started, or the core hadn't read what was sent before.
    Busy,
    /// Only the attached core may ask that.
    NotAttached,
    /// The descriptor that should have come along didn't, or it is no regular file. The lock that was held stays.
    Lock,
    // about one message, or the child it names
    /// It can't be read, or is of a type this holder doesn't know.
    Message,
    NoChild,
    /// A kind of child it doesn't know or doesn't start, or one that has no such thing: only a terminal has a size.
    Kind,
    /// A limit on the child that it doesn't know.
    Confinement,
    Launch,
    /// It holds as many of that kind as it can.
    NoRoom,
    /// Input that doesn't start where the last ended.
    Gap,
    /// Input that finds the buffer full. None of it was accepted.
    InputFull,
    /// The input doesn't end where `CLOSE_INPUT` says.
    InputEnd,
    /// An offset outside the output that is held and was sent.
    Confirm,
    /// From a newer holder.
    Other(u64),
}

const CODES: [(Code, u64); 16] = [
    (Code::Wire, 1),
    (Code::Reserved, 2),
    (Code::Upgrade, 3),
    (Code::Busy, 4),
    (Code::NotAttached, 5),
    (Code::Lock, 6),
    (Code::Message, 16),
    (Code::NoChild, 17),
    (Code::Kind, 18),
    (Code::Confinement, 19),
    (Code::Launch, 20),
    (Code::NoRoom, 21),
    (Code::Gap, 22),
    (Code::InputFull, 23),
    (Code::InputEnd, 24),
    (Code::Confirm, 25),
];

impl Code {
    pub fn all() -> impl Iterator<Item = Self> {
        CODES.iter().map(|(code, _)| *code)
    }
    pub fn number(self) -> u64 {
        match self {
            Self::Other(number) => number,
            known => CODES.iter().find(|(code, _)| *code == known).expect("every code is in the table").1,
        }
    }
    pub fn of(number: u64) -> Self {
        CODES.iter().find(|(_, n)| *n == number).map_or(Self::Other(number), |(code, _)| *code)
    }
}

/// What is wrong with a message, in words for a log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault(pub Code, pub &'static str);

/// Bytes of a stream, from `offset` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece<'a> {
    pub offset: u64,
    pub bytes: &'a [u8],
}

/// What must hold for text that is only meant for a shell at its prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Needs {
    /// The shell itself is in front, and all earlier input is written.
    InFront = 1,
    /// That, and it is still the same program and takes keys one by one.
    LineEditing = 2,
}

/// What became of such a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum InputResult {
    Written = 1,
    /// Something else is in front, or earlier input still waits, or it can't be told. Nothing was written.
    Busy = 2,
    /// The child has ended or reads no more. Nothing was written.
    Gone = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Whom {
    Process = 1,
    /// Its whole process group.
    Group = 2,
}

/// How a core leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Leave {
    /// The children go on, and no core is started.
    Stay = 1,
    /// The same, and only the core that brings the secret of `BYE` may attach next, for a while.
    Successor = 2,
    /// Every child ends, and the holder too.
    EndAll = 3,
}

/// What is asked of the watch over the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Supervise<'a> {
    /// From the attached core: this program is the core. Start it again if it goes without a word.
    Watch { program: &'a str },
    /// From a window, as its first and only frame.
    Status,
    /// The same: start the core before this one now, if none is attached.
    UsePrevious,
}

/// From the core.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToHolder<'a> {
    /// The first frame. What the attached core sent before is done first, then every older link ends, then comes the
    /// answer. `wire` is all that the core speaks. A holder that is too old for it welcomes it too, since only then can
    /// it be asked to upgrade.
    Hello {
        wire: Versions,
        secret: Option<&'a [u8; 32]>,
    },
    /// From the attached core, as the last frame on its link. The link ends and the core attaches again, or `REFUSED`
    /// comes and the link goes on. A core may also send it after a `WELCOME` in a version it no longer speaks. `wire`
    /// is all that the core speaks: the holder refuses a program that shares none of it.
    Upgrade {
        wire: Versions,
        program: &'a str,
    },
    /// The mark of the core's store, which the holder doesn't understand: after `LISTED`, and after every commit
    /// before acting on it.
    Stored {
        mark: &'a [u8],
    },
    /// Starts a child, and its output on this link. A key the holder knows starts nothing.
    Spawn {
        key: ChildKey,
        launch: Launch,
    },
    /// The first on a link starts the output from here. For a stdio child it also says that everything before it is
    /// stored, and frees it. A terminal's last output is kept either way, and if its start is gone already, the
    /// output goes on from the oldest that is there.
    Confirm {
        key: ChildKey,
        offset: u64,
    },
    /// Any piece of the input. What was accepted is skipped, and a gap is refused. Once the input is over it is
    /// dropped without an error; the record says how far it got.
    Input {
        key: ChildKey,
        piece: Piece<'a>,
    },
    /// The input ends here. It takes effect after the last byte, and asking again is harmless.
    CloseInput {
        key: ChildKey,
        offset: u64,
    },
    /// Text for a shell at its prompt, all of it or nothing. `INPUT_RESULT` answers, with the same number. It is no part
    /// of the input that has offsets, whether it was taken or not. If the answer gets lost, nobody knows.
    InputIfIdle {
        key: ChildKey,
        ask: u64,
        needs: Needs,
        text: &'a [u8],
    },
    Resize {
        key: ChildKey,
        size: Size,
    },
    Signal {
        key: ChildKey,
        signal: u8,
        whom: Whom,
    },
    /// Kills it if it runs, drops everything of it, and forgets it once it is reaped. Nobody hears of it again. A
    /// terminal is hung up first, so that a shell can end its jobs, and killed if it still runs after that.
    Release {
        key: ChildKey,
    },
    /// What is in front in a terminal? `FRONT_IS` answers, with the same number.
    Front {
        key: ChildKey,
        ask: u64,
    },
    /// `PONG` answers, with the same number.
    Ping {
        ask: u64,
    },
    /// `SUPERVISION` answers.
    Supervise(Supervise<'a>),
    /// `BYE` answers, and is the last frame. **A core waits for it before it ends:** on macOS nothing counts that a process
    /// left unread when it ended, and then its goodbye is taken for a crash, and a core is started again.
    Goodbye(Leave),
    /// The descriptor that comes with this frame's first byte is to be held, through upgrades too, and given to the
    /// next core. No child gets it.
    KeepLock,
    /// Whether the children go on when the core is gone: a holder takes it that they do until it is told, and an upgrade doesn't
    /// change what it was told. If not, every child ends as soon as no core is attached, unless a successor was named or the
    /// holder has just replaced itself: then they wait for that core, for a while.
    Keep {
        sessions: bool,
    },
}

/// From the holder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToCore<'a> {
    /// `wire` is what both speak from now on: the lower of the two newest. If this core no longer speaks it, all it
    /// may send is `UPGRADE`. `mark` is the last one the holder was told.
    Welcome {
        wire: u32,
        instance: Instance,
        mark: &'a [u8],
    },
    /// `wire` is the newest the holder speaks. `key`: the child it is about, or none.
    Refused {
        key: Option<ChildKey>,
        code: Code,
        wire: u32,
        text: &'a str,
    },
    /// Comes right after `WELCOME`.
    Holder(HolderRecord),
    Child {
        key: ChildKey,
        kind: crate::launch::Kind,
        record: ChildRecord,
    },
    /// Every child has been named.
    Listed,
    Output {
        key: ChildKey,
        piece: Piece<'a>,
    },
    /// A stdio child's error output. Nobody confirms it, and some may be missing: then the offset jumps.
    Errors {
        key: ChildKey,
        piece: Piece<'a>,
    },
    InputResult {
        key: ChildKey,
        ask: u64,
        result: InputResult,
    },
    FrontIs {
        key: ChildKey,
        ask: u64,
        front: Front,
    },
    Pong {
        ask: u64,
    },
    Supervision(Supervision),
    /// The holder has read all that came before, and says nothing more. `secret`: for the successor.
    Bye {
        secret: Option<&'a [u8; 32]>,
    },
    /// Before `LISTED`: the lock that an older core left, as the descriptor that comes with this frame's first byte.
    LockHeld,
}

const fn message(why: &'static str) -> Fault {
    Fault(Code::Message, why)
}

impl<'a> ToHolder<'a> {
    /// Appends the frame. Refused is what the holder would refuse; nothing is appended then.
    pub fn put(&self, out: &mut Vec<u8>) -> Result<(), Fault> {
        let none: &[u8] = &[];
        match self {
            Self::Hello { wire, secret } => put(out, Type::Hello, 0, put_versions(*wire)?, secret.map_or(none, |s| s)),
            Self::Upgrade { wire, program } => put(out, Type::Upgrade, 0, put_versions(*wire)?, path(program.as_bytes())?.as_bytes()),
            Self::Stored { mark } => put(out, Type::Stored, 0, 0, bounded_mark(mark)?),
            Self::Spawn { key, launch } => put(out, Type::Spawn, key.get(), launch.kind() as u64, &launch.write()?),
            Self::Confirm { key, offset } => put(out, Type::Confirm, key.get(), bounded(*offset, 0)?, none),
            Self::Input { key, piece } => put_piece(out, Type::Input, *key, piece)?,
            Self::CloseInput { key, offset } => put(out, Type::CloseInput, key.get(), bounded(*offset, 0)?, none),
            Self::InputIfIdle { key, ask, needs, text } => {
                let data = [&[*needs as u8], *text].concat();
                if data.len() > crate::frame::data_max(Type::InputIfIdle as u8) {
                    return Err(message("a text that is too long to be written at once"));
                }
                put(out, Type::InputIfIdle, key.get(), *ask, &data);
            }
            Self::Resize { key, size } => {
                if !size.fits() {
                    return Err(message("a size no terminal has"));
                }
                let sides = [size.columns, size.rows, size.width, size.height].map(u16::to_le_bytes);
                put(out, Type::Resize, key.get(), 0, sides.as_flattened());
            }
            Self::Signal { key, signal, whom } => put(out, Type::Signal, key.get(), signal_number(u64::from(*signal))?.into(), &[*whom as u8]),
            Self::Release { key } => put(out, Type::Release, key.get(), 0, none),
            Self::Front { key, ask } => put(out, Type::Front, key.get(), *ask, none),
            Self::Ping { ask } => put(out, Type::Ping, 0, *ask, none),
            Self::Supervise(ask) => {
                let (number, program) = match ask {
                    Supervise::Watch { program } => (1, path(program.as_bytes())?),
                    Supervise::Status => (2, ""),
                    Supervise::UsePrevious => (3, ""),
                };
                put(out, Type::Supervise, 0, number, program.as_bytes());
            }
            Self::Goodbye(leave) => put(out, Type::Goodbye, 0, *leave as u64, none),
            Self::KeepLock => put(out, Type::KeepLock, 0, 0, none),
            Self::Keep { sessions } => put(out, Type::Keep, 0, u64::from(*sessions), none),
        }
        Ok(())
    }

    /// Reads a frame from the core. A type that is meant for the core, or that isn't known, is a [`Code::Message`].
    pub fn read(frame: &Frame<'a>) -> Result<Self, Fault> {
        let Frame { key, number, data, .. } = *frame;
        let t = Type::of(frame.number_of_type).ok_or(message("a type of message this holder doesn't know"))?;
        let child = || ChildKey::new(key).ok_or(message("no child is named"));
        let empty = || if data.is_empty() { Ok(()) } else { Err(message("bytes where none belong")) };
        let about_a_child = matches!(t, Type::Spawn | Type::Confirm | Type::Input | Type::CloseInput | Type::InputIfIdle | Type::Resize | Type::Signal | Type::Release | Type::Front);
        if !about_a_child && key != 0 {
            return Err(message("a child is named where none belongs"));
        }
        Ok(match t {
            Type::Hello => Self::Hello { wire: versions(number)?, secret: optional_secret(data)? },
            Type::Upgrade => Self::Upgrade { wire: versions(number)?, program: path(data)? },
            Type::Stored => Self::Stored { mark: bounded_mark(data)? },
            Type::Spawn => Self::Spawn { key: child()?, launch: Launch::read(number, data)? },
            Type::Confirm => empty().and(Ok(Self::Confirm { key: child()?, offset: bounded(number, 0)? }))?,
            Type::Input => Self::Input { key: child()?, piece: piece(number, data)? },
            Type::CloseInput => empty().and(Ok(Self::CloseInput { key: child()?, offset: bounded(number, 0)? }))?,
            Type::InputIfIdle => {
                let (needs, text) = data.split_first().ok_or(message("no text"))?;
                let needs = match needs {
                    1 => Needs::InFront,
                    2 => Needs::LineEditing,
                    _ => return Err(message("a condition this holder doesn't know")),
                };
                Self::InputIfIdle { key: child()?, ask: number, needs, text }
            }
            Type::Resize => {
                let sides: &[u8; 8] = data.try_into().map_err(|_| message("not a size"))?;
                let side = |i: usize| u16::from_le_bytes([sides[2 * i], sides[2 * i + 1]]);
                let size = Size { columns: side(0), rows: side(1), width: side(2), height: side(3) };
                if !size.fits() {
                    return Err(message("a size no terminal has"));
                }
                Self::Resize { key: child()?, size }
            }
            Type::Signal => {
                let whom = match data {
                    [1] => Whom::Process,
                    [2] => Whom::Group,
                    _ => return Err(message("a signal for nobody")),
                };
                Self::Signal { key: child()?, signal: signal_number(number)?, whom }
            }
            Type::Release => empty().and(Ok(Self::Release { key: child()? }))?,
            Type::Front => empty().and(Ok(Self::Front { key: child()?, ask: number }))?,
            Type::Ping => empty().and(Ok(Self::Ping { ask: number }))?,
            Type::Supervise => Self::Supervise(match number {
                1 => Supervise::Watch { program: path(data)? },
                2 => empty().and(Ok(Supervise::Status))?,
                3 => empty().and(Ok(Supervise::UsePrevious))?,
                _ => return Err(message("a wish this holder doesn't know")),
            }),
            Type::Goodbye => {
                empty()?;
                Self::Goodbye(match number {
                    1 => Leave::Stay,
                    2 => Leave::Successor,
                    3 => Leave::EndAll,
                    _ => return Err(message("a goodbye this holder doesn't know")),
                })
            }
            Type::KeepLock => empty().and(the_lock(frame)).and(Ok(Self::KeepLock))?,
            Type::Keep if number <= 1 => empty().and(Ok(Self::Keep { sessions: number == 1 }))?,
            Type::Keep => return Err(message("neither yes nor no")),
            _ => return Err(message("a message that only a holder sends")),
        })
    }
}

impl<'a> ToCore<'a> {
    /// Appends the frame. Only what doesn't fit is refused, and a refusal's text is cut instead.
    pub fn put(&self, out: &mut Vec<u8>) -> Result<(), Fault> {
        let none: &[u8] = &[];
        match self {
            Self::Welcome { wire, instance, mark } => put(out, Type::Welcome, 0, u64::from(*wire), &[&instance.0, bounded_mark(mark)?].concat()),
            Self::Refused { key, code, wire, text } => {
                let text = &text[..text.floor_char_boundary(TEXT_MAX)];
                put(out, Type::Refused, key.map_or(0, ChildKey::get), code.number(), &[&wire.to_le_bytes(), text.as_bytes()].concat());
            }
            Self::Holder(record) => put_json(out, Type::Holder, 0, 0, record)?,
            Self::Child { key, kind, record } => {
                record.check(*kind).map_err(message)?;
                put_json(out, Type::Child, key.get(), *kind as u64, record)?;
            }
            Self::Listed => put(out, Type::Listed, 0, 0, none),
            Self::Output { key, piece } => put_piece(out, Type::Output, *key, piece)?,
            Self::Errors { key, piece } => put_piece(out, Type::Errors, *key, piece)?,
            Self::InputResult { key, ask, result } => put(out, Type::InputResult, key.get(), *ask, &[*result as u8]),
            Self::FrontIs { key, ask, front } => put_json(out, Type::FrontIs, key.get(), *ask, front)?,
            Self::Pong { ask } => put(out, Type::Pong, 0, *ask, none),
            Self::Supervision(record) => put_json(out, Type::Supervision, 0, 0, record)?,
            Self::Bye { secret } => put(out, Type::Bye, 0, 0, secret.map_or(none, |s| s)),
            Self::LockHeld => put(out, Type::LockHeld, 0, 0, none),
        }
        Ok(())
    }

    /// Reads a frame from the holder.
    pub fn read(frame: &Frame<'a>) -> Result<Self, Fault> {
        let Frame { key, number, data, .. } = *frame;
        let child = || ChildKey::new(key).ok_or(message("no child is named"));
        let Some(t) = Type::of(frame.number_of_type) else { return Err(message("a type of message this core doesn't know")) };
        Ok(match t {
            Type::Welcome => {
                let (instance, mark) = data.split_first_chunk::<16>().ok_or(message("a WELCOME that is too short"))?;
                Self::Welcome { wire: wire(number)?, instance: Instance(*instance), mark: bounded_mark(mark)? }
            }
            Type::Refused => {
                let (wire, text) = data.split_first_chunk::<4>().ok_or(message("a REFUSED that is too short"))?;
                let text = str::from_utf8(text).map_err(|_| message("a REFUSED that isn't text"))?;
                Self::Refused { key: ChildKey::new(key), code: Code::of(number), wire: u32::from_le_bytes(*wire), text }
            }
            Type::Holder => Self::Holder(json(data)?),
            Type::Child => {
                let record: ChildRecord = json(data)?;
                let kind = crate::launch::Kind::of(number)?;
                record.check(kind).map_err(message)?;
                Self::Child { key: child()?, kind, record }
            }
            Type::Listed => Self::Listed,
            Type::Output => Self::Output { key: child()?, piece: piece(number, data)? },
            Type::Errors => Self::Errors { key: child()?, piece: piece(number, data)? },
            Type::InputResult => {
                let result = match data {
                    [1] => InputResult::Written,
                    [2] => InputResult::Busy,
                    [3] => InputResult::Gone,
                    _ => return Err(message("a result this core doesn't know")),
                };
                Self::InputResult { key: child()?, ask: number, result }
            }
            Type::FrontIs => Self::FrontIs { key: child()?, ask: number, front: json(data)? },
            Type::Pong => Self::Pong { ask: number },
            Type::Supervision => Self::Supervision(json(data)?),
            Type::Bye => Self::Bye { secret: optional_secret(data)? },
            Type::LockHeld => the_lock(frame).and(Ok(Self::LockHeld))?,
            _ => return Err(message("a message that only a core sends")),
        })
    }
}

fn put(out: &mut Vec<u8>, t: Type, key: u64, number: u64, data: &[u8]) {
    Frame { number_of_type: t as u8, key, number, data, descriptor: t.brings_the_lock() }.put(out);
}

fn put_piece(out: &mut Vec<u8>, t: Type, key: ChildKey, piece: &Piece) -> Result<(), Fault> {
    if piece.bytes.len() > crate::limits::PIECE_MAX {
        return Err(message("a piece that is too long"));
    }
    put(out, t, key.get(), bounded(piece.offset, piece.bytes.len())?, piece.bytes);
    Ok(())
}

fn put_json(out: &mut Vec<u8>, t: Type, key: u64, number: u64, record: &impl Serialize) -> Result<(), Fault> {
    let data = serde_json::to_vec(record).map_err(|_| message("a record that can't be written"))?;
    if data.len() > crate::frame::data_max(t as u8) {
        return Err(message("a record that is too long"));
    }
    put(out, t, key, number, &data);
    Ok(())
}

fn the_lock(frame: &Frame) -> Result<(), Fault> {
    if frame.descriptor { Ok(()) } else { Err(Fault(Code::Lock, "no lock came with it")) }
}

fn json<T: DeserializeOwned>(data: &[u8]) -> Result<T, Fault> {
    serde_json::from_slice(data).map_err(|_| message("a record that can't be read"))
}

fn wire(number: u64) -> Result<u32, Fault> {
    u32::try_from(number).ok().filter(|w| *w > 0).ok_or(message("no wire version"))
}

/// The newest in the lower half, the oldest in the upper one.
fn versions(number: u64) -> Result<Versions, Fault> {
    let wire = Versions { oldest: (number >> 32) as u32, newest: number as u32 };
    if wire.is_a_range() { Ok(wire) } else { Err(message("no wire versions")) }
}

fn put_versions(wire: Versions) -> Result<u64, Fault> {
    let number = u64::from(wire.oldest) << 32 | u64::from(wire.newest);
    versions(number).and(Ok(number))
}

fn path(data: &[u8]) -> Result<&str, Fault> {
    str::from_utf8(data).ok().filter(|p| is_path(p)).ok_or(message("not an absolute path"))
}

fn optional_secret(data: &[u8]) -> Result<Option<&[u8; 32]>, Fault> {
    if data.is_empty() { Ok(None) } else { data.try_into().map(Some).map_err(|_| message("a secret of another length")) }
}

fn bounded_mark(mark: &[u8]) -> Result<&[u8], Fault> {
    if mark.len() <= MARK_MAX { Ok(mark) } else { Err(message("a mark that is too long")) }
}

fn piece(offset: u64, bytes: &[u8]) -> Result<Piece<'_>, Fault> {
    Ok(Piece { offset: bounded(offset, bytes.len())?, bytes })
}

fn bounded(offset: u64, length: usize) -> Result<u64, Fault> {
    end_of(offset, length).map(|_| offset).ok_or(message("an offset no stream reaches"))
}

fn signal_number(number: u64) -> Result<u8, Fault> {
    if (1..=SIGNAL_MAX).contains(&number) { Ok(number as u8) } else { Err(message("not a signal")) }
}
