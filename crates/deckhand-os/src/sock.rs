//! Unix sockets, and descriptors sent over them. Who is at the other end, `deckhand-trust` says.

use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use rustix::net::{AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix, SocketFlags, SocketType};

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

/// The next one that waits to be let in. `WouldBlock`: nobody. `ConnectionAborted`: it has left again.
pub fn accept(listener: impl AsFd) -> io::Result<OwnedFd> {
    #[cfg(target_os = "linux")]
    let socket = rustix::net::accept_with(listener, FLAGS)?;
    #[cfg(not(target_os = "linux"))]
    let socket = rustix::net::accept(listener)?;
    prepare(&socket)?;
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

#[derive(Debug)]
pub struct Received {
    /// 0: the other end is closed.
    pub bytes: usize,
    /// What came with them. Dropping one closes it.
    pub fds: Vec<OwnedFd>,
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
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(KERNEL_MOST))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    #[cfg(target_os = "linux")]
    let flags = RecvFlags::DONTWAIT | RecvFlags::CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let flags = RecvFlags::DONTWAIT;
    let got = rustix::net::recvmsg(socket, &mut [IoSliceMut::new(into)], &mut control, flags)?;
    let mut fds = vec![];
    for message in control.drain() {
        if let RecvAncillaryMessage::ScmRights(sent) = message {
            fds.extend(sent);
        }
    }
    if got.flags.contains(ReturnFlags::CTRUNC) {
        return Err(io::Error::other("fewer descriptors came than were sent"));
    }
    #[cfg(not(target_os = "linux"))]
    for fd in &fds {
        crate::fd::keep(fd)?;
    }
    Ok(Received { bytes: got.bytes, fds })
}
