//! The task channel a domain inherits at [`CHANNEL_FD`]. It carries no
//! credential: the server end is bound to the domain's task. A client
//! dials by writing one byte and receives a private connection descriptor;
//! each connection carries length-prefixed JSON frames.
use std::io::{self, Read, Write};

use serde_json::Value;
#[cfg(unix)]
use std::os::{
    fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    unix::net::UnixStream,
};

pub const CHANNEL_FD: i32 = 3;
/// Set in process domains so the task-mode CLI knows its channel.
pub const CHANNEL_ENV: &str = "RUSHDINO_TASK_CHANNEL";
pub const REQUEST_MAX: usize = 256 * 1024;
pub const REPLY_MAX: usize = 8 * 1024 * 1024;
#[cfg(unix)]
const DIAL: u8 = b'd';

/// Sends `fd` with one data byte.
#[cfg(unix)]
pub fn send_fd(socket: &impl AsRawFd, fd: RawFd) -> io::Result<()> {
    let mut byte = [DIAL];
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut control = [0u64; 4];
    // SAFETY: a zeroed msghdr is valid; the pointers below outlive sendmsg.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &raw mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    // SAFETY: CMSG_SPACE is a pure size computation.
    message.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as u32) } as _;
    // SAFETY: the control buffer holds one aligned cmsghdr and its data.
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&raw const message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as _;
        std::ptr::write_unaligned(libc::CMSG_DATA(header).cast::<RawFd>(), fd);
    }
    loop {
        // SAFETY: the message and its buffers are valid for the call.
        let sent = unsafe { libc::sendmsg(socket.as_raw_fd(), &raw const message, 0) };
        match sent {
            1 => return Ok(()),
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            -1 => return Err(io::Error::last_os_error()),
            _ => return Err(io::Error::other("short descriptor send")),
        }
    }
}

/// Receives one byte and the descriptor sent with it; `None` at EOF. The
/// descriptor is close-on-exec.
#[cfg(unix)]
pub fn recv_fd(socket: &impl AsRawFd) -> io::Result<Option<OwnedFd>> {
    let mut byte = [0u8];
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut control = [0u64; 4];
    // SAFETY: a zeroed msghdr is valid; the pointers below outlive recvmsg.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &raw mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = size_of_val(&control) as _;
    let received = loop {
        // SAFETY: the message and its buffers are valid for the call.
        let received = unsafe { libc::recvmsg(socket.as_raw_fd(), &raw mut message, 0) };
        if received == -1 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        break received;
    };
    match received {
        0 => return Ok(None),
        -1 => return Err(io::Error::last_os_error()),
        _ => {}
    }
    // SAFETY: the kernel filled the control buffer described by `message`.
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&raw const message);
        if header.is_null()
            || (*header).cmsg_level != libc::SOL_SOCKET
            || (*header).cmsg_type != libc::SCM_RIGHTS
        {
            return Err(io::Error::other("no descriptor with the dial reply"));
        }
        let fd = std::ptr::read_unaligned(libc::CMSG_DATA(header).cast::<RawFd>());
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        Ok(Some(OwnedFd::from_raw_fd(fd)))
    }
}

/// A private connection over the inherited channel.
#[cfg(unix)]
pub fn dial(channel: RawFd) -> io::Result<UnixStream> {
    // SAFETY: borrows the inherited descriptor without taking ownership.
    let socket = std::mem::ManuallyDrop::new(unsafe { UnixStream::from_raw_fd(channel) });
    (&*socket).write_all(&[DIAL])?;
    let fd = recv_fd(&*socket)?.ok_or_else(|| io::Error::other("the task channel is closed"))?;
    Ok(UnixStream::from(fd))
}

/// Answers one dial on the server end with a fresh connection; `None` once
/// every holder of the domain end has closed it. Returns our end and the
/// sent end, which the caller keeps until the dialer has used its copy.
#[cfg(unix)]
pub fn accept(server_end: &UnixStream) -> io::Result<Option<(UnixStream, UnixStream)>> {
    let mut byte = [0u8];
    loop {
        match (&*server_end).read(&mut byte) {
            Ok(0) => return Ok(None),
            Ok(_) if byte[0] == DIAL => break,
            Ok(_) => return Err(io::Error::other("unexpected byte on the task channel")),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let (ours, theirs) = UnixStream::pair()?;
    send_fd(server_end, theirs.as_raw_fd())?;
    Ok(Some((ours, theirs)))
}

pub fn write_frame(stream: &mut impl Write, frame: &Value, max: usize) -> io::Result<()> {
    let data = frame.to_string().into_bytes();
    if data.len() > max {
        return Err(io::Error::other("oversized frame"));
    }
    let mut out = u32::try_from(data.len())
        .expect("bounded frame")
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(&data);
    stream.write_all(&out)
}

/// The next frame; `None` at a clean EOF between frames.
pub fn read_frame(stream: &mut impl Read, max: usize) -> io::Result<Option<Value>> {
    let mut header = [0u8; 4];
    match stream.read_exact(&mut header) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let size = u32::from_be_bytes(header) as usize;
    if size > max {
        return Err(io::Error::other("oversized frame"));
    }
    let mut data = vec![0u8; size];
    stream.read_exact(&mut data)?;
    serde_json::from_slice::<Value>(&data)
        .ok()
        .filter(Value::is_object)
        .map(Some)
        .ok_or_else(|| io::Error::other("malformed frame"))
}
