//! Unix sockets, and descriptors sent over them. Who is at the other end, `deckhand-trust` says.

use std::ffi::c_int;
use std::io::{self, IoSlice};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use rustix::net::{AddressFamily, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix, SocketFlags, SocketType};

/// The most descriptors that a kernel takes with one message: 253 on Linux, 254 on macOS.
const KERNEL_MOST: usize = 254;
/// The most that [`send`] takes at once.
pub const DESCRIPTORS_MOST: usize = 253;

/// Makes a socket that came from elsewhere like those made here: it doesn't block, no started program gets it, and
/// writing to one whose other end is gone is an error, not a signal.
pub fn prepare(socket: impl AsFd) -> io::Result<()> {
    crate::fd::keep(&socket)?;
    crate::fd::dont_block(&socket)?;
    #[cfg(target_os = "macos")]
    rustix::net::sockopt::set_socket_nosigpipe(&socket, true)?;
    Ok(())
}

/// Linux: no program that another thread starts at this moment gets it either.
#[cfg(target_os = "linux")]
const FLAGS: SocketFlags = SocketFlags::CLOEXEC;
#[cfg(not(target_os = "linux"))]
const FLAGS: SocketFlags = SocketFlags::empty();

fn new() -> io::Result<OwnedFd> {
    let socket = rustix::net::socket_with(AddressFamily::UNIX, SocketType::STREAM, FLAGS, None)?;
    prepare(&socket)?;
    Ok(socket)
}

pub fn pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let (a, b) = rustix::net::socketpair(AddressFamily::UNIX, SocketType::STREAM, FLAGS, None)?;
    prepare(&a)?;
    prepare(&b)?;
    Ok((a, b))
}

/// Listens on `path`, which must not exist, in a folder that only this user can enter (else `PermissionDenied`): that
/// is what keeps others out from the first moment on.
pub fn listen(path: &Path) -> io::Result<OwnedFd> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?.metadata()?;
    if folder.uid() != rustix::process::geteuid().as_raw() || folder.mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "others can enter the socket's folder"));
    }
    let socket = new()?;
    rustix::net::bind(&socket, &SocketAddrUnix::new(path)?)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    listen_again(&socket)?;
    Ok(socket)
}

/// Linux: from now on, whoever connects is told that this process listens, not the one that listened before. For a
/// holder's copy that takes over.
pub fn listen_again(listener: impl AsFd) -> io::Result<()> {
    Ok(rustix::net::listen(listener, 16)?)
}

/// `NotFound`: there is no such socket. `WouldBlock`: too many wait to be let in. `ConnectionRefused`: nobody listens
/// there any more, or, on macOS, too many wait: it is asked again a few times before it is taken for a dead one's.
pub fn connect(path: &Path) -> io::Result<OwnedFd> {
    let socket = new()?;
    rustix::net::connect(&socket, &SocketAddrUnix::new(path)?)?;
    Ok(socket)
}

/// Whether somebody listens there. Nothing is said to them. An error: it can't be told, and may be this process's own trouble.
pub fn is_answered(path: &Path) -> io::Result<bool> {
    // (macOS refuses also if too many wait to be let in, and whoever lives lets them in soon)
    const ASKED: u32 = if cfg!(target_os = "macos") { 5 } else { 1 };
    for n in 1.. {
        match connect(path) {
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break, // so many wait there already
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused && n < ASKED => std::thread::sleep(std::time::Duration::from_millis(20)),
            // (macOS says that of what is no socket)
            Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound) || e.raw_os_error() == Some(libc::ENOTSOCK) => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// The next one that waits to be let in. `WouldBlock`: nobody. `ConnectionAborted`: it has left again.
pub fn accept(listener: impl AsFd) -> io::Result<OwnedFd> {
    #[cfg(target_os = "linux")]
    let socket = rustix::net::accept_with(listener, FLAGS)?;
    #[cfg(not(target_os = "linux"))]
    let socket = rustix::net::accept(listener)?;
    // (macOS prepares no socket whose other end has gone)
    prepare(&socket).map_err(|e| if e.raw_os_error() == Some(libc::EINVAL) { io::ErrorKind::ConnectionAborted.into() } else { e })?;
    Ok(socket)
}

/// Writes what goes now, at least a byte, and says how much that was. `fds` go with the first byte, all or none.
pub fn send(socket: impl AsFd, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> io::Result<usize> {
    assert!(!bytes.is_empty() && fds.len() <= DESCRIPTORS_MOST, "descriptors go with a byte, and only so many");
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(KERNEL_MOST))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !fds.is_empty() {
        assert!(control.push(SendAncillaryMessage::ScmRights(fds)), "there is room for the most");
    }
    #[cfg(target_os = "linux")]
    let flags = SendFlags::NOSIGNAL;
    #[cfg(not(target_os = "linux"))]
    let flags = SendFlags::empty();
    Ok(rustix::net::sendmsg(socket, &[IoSlice::new(bytes)], &mut control, flags)?)
}

/// Linux: from now on the system names the writer of all that comes ([`Received::writer`]). Asked of a listener, it holds
/// for each socket that is accepted there, from its first byte on. macOS doesn't do that: there, who used the other end last
/// is asked after each read, and that needn't be who wrote.
#[cfg(target_os = "linux")]
pub fn name_writers(socket: impl AsFd) -> io::Result<()> {
    Ok(rustix::net::sockopt::set_socket_passcred(socket, true)?)
}

/// A process, as the system named it when it wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Writer {
    pub pid: i32,
    pub user: u32,
}

#[derive(Debug)]
pub struct Received {
    /// 0: the other end is closed.
    pub bytes: usize,
    /// What came with them. Dropping one closes it.
    pub fds: Vec<OwnedFd>,
    /// Who wrote them, all of them. Only on Linux, and only if that was asked for ([`name_writers`]). `None` then: it is
    /// nobody that can be named, such as a process outside of our container.
    pub writer: Option<Writer>,
}

/// Reads what is there. **Every read of a socket whose other end may be a stranger's goes through this one:** macOS puts
/// sent descriptors into the reading process even if it uses plain `read`, says nothing about it, and lets started
/// programs inherit them.
///
/// If not every descriptor that was sent could be had, because this process has too many, that is an error and those that
/// came are closed. The bytes are gone, so the link is of no use any more.
pub fn receive(socket: impl AsFd, into: &mut [u8]) -> io::Result<Received> {
    assert!(!into.is_empty(), "nothing read would look like the end");
    // There must be room for all that can come: what doesn't fit is open on macOS all the same, and nobody knows
    const ROOM: usize = 2048;
    // SAFETY: it only computes a size.
    const _: () = assert!(ROOM >= unsafe { libc::CMSG_SPACE((KERNEL_MOST * size_of::<c_int>()) as u32) as usize + 64 });
    let mut control = [0_u64; ROOM / 8]; // aligned as a control message has to be
    let mut space = libc::iovec { iov_base: into.as_mut_ptr().cast(), iov_len: into.len() };
    // SAFETY: a msghdr of zeros is an empty one.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    (message.msg_iov, message.msg_iovlen) = (&mut space, 1);
    (message.msg_control, message.msg_controllen) = (control.as_mut_ptr().cast(), ROOM as _);
    #[cfg(target_os = "linux")]
    let flags = libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let flags = libc::MSG_DONTWAIT;
    // SAFETY: `message` points to `into` and `control`, both writable for the lengths it says, and both outlive the call.
    let bytes = unsafe { libc::recvmsg(socket.as_fd().as_raw_fd(), &mut message, flags) };
    let bytes = usize::try_from(bytes).map_err(|_| io::Error::last_os_error())?;
    let mut fds = vec![];
    #[cfg_attr(not(target_os = "linux"), expect(unused_mut, reason = "only Linux names it"))]
    let mut writer = None;
    // SAFETY: recvmsg filled `message` in, `control` still lives, and each header lies within the length it set. What is
    // read lies within the length that its header says. The descriptors are new, and nobody else knows them.
    unsafe {
        let mut head = libc::CMSG_FIRSTHDR(&message);
        while let Some(it) = head.as_ref() {
            #[allow(clippy::unnecessary_cast, reason = "macOS counts in 32 bits")]
            let (data, length) = (libc::CMSG_DATA(it), it.cmsg_len as usize - libc::CMSG_LEN(0) as usize);
            match (it.cmsg_level, it.cmsg_type) {
                (libc::SOL_SOCKET, libc::SCM_RIGHTS) => {
                    let count = length / size_of::<c_int>();
                    fds.extend((0..count).map(|i| OwnedFd::from_raw_fd(data.cast::<c_int>().add(i).read_unaligned())));
                }
                #[cfg(target_os = "linux")]
                (libc::SOL_SOCKET, libc::SCM_CREDENTIALS) if length >= size_of::<libc::ucred>() => {
                    let it = data.cast::<libc::ucred>().read_unaligned();
                    writer = (it.pid > 0).then_some(Writer { pid: it.pid, user: it.uid });
                }
                _ => {}
            }
            head = libc::CMSG_NXTHDR(&message, it);
        }
    }
    if message.msg_flags & libc::MSG_CTRUNC != 0 {
        return Err(io::Error::other("fewer descriptors came than were sent"));
    }
    #[cfg(not(target_os = "linux"))]
    for fd in &fds {
        crate::fd::keep(fd)?;
    }
    Ok(Received { bytes, fds, writer })
}
