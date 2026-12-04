//! Zero-downtime `SCM_RIGHTS` file descriptor passing over Unix Domain Sockets.
//!
//! Carefully adheres to macOS (`aarch64` & `x86_64`) 4-byte `cmsghdr` alignment (`__DARWIN_ALIGN32`),
//! `cmsg_len: socklen_t (u32)`, `msg_iovlen: c_int (i32)`, and `SOL_SOCKET = 0xffff`.

use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

pub const MAX_PASSED_FDS: usize = 16;

/// Sends a byte payload (>0 bytes required on stream/seqpacket Unix sockets) along with
/// up to `MAX_PASSED_FDS` open file descriptors via `SCM_RIGHTS`.
pub fn send_fds_with_payload(sock_fd: RawFd, payload: &[u8], fds: &[RawFd]) -> io::Result<()> {
    if payload.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "SCM_RIGHTS requires at least 1 payload byte",
        ));
    }
    if fds.len() > MAX_PASSED_FDS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("cannot pass more than {MAX_PASSED_FDS} FDs in one message"),
        ));
    }

    let mut iov = libc::iovec {
        iov_base: payload.as_ptr().cast_mut().cast::<libc::c_void>(),
        iov_len: payload.len(),
    };

    let fds_byte_len = std::mem::size_of_val(fds);
    let cmsg_space = if fds.is_empty() {
        0usize
    } else {
        unsafe { libc::CMSG_SPACE(fds_byte_len as libc::c_uint) as usize }
    };

    // Over-align control buffer to 8 bytes (satisfies both macOS 4-byte and POSIX 8-byte align)
    let mut cmsg_storage = vec![0u64; cmsg_space.div_ceil(8).max(1)];

    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &raw mut iov;
    msg.msg_iovlen = 1;

    if !fds.is_empty() {
        msg.msg_control = cmsg_storage.as_mut_ptr().cast::<libc::c_void>();
        msg.msg_controllen = cmsg_space as libc::socklen_t;

        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&raw const msg);
            if cmsg.is_null() {
                return Err(io::Error::other("CMSG_FIRSTHDR returned null"));
            }
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(fds_byte_len as libc::c_uint) as libc::socklen_t;
            let data_ptr = libc::CMSG_DATA(cmsg).cast::<RawFd>();
            std::ptr::copy_nonoverlapping(fds.as_ptr(), data_ptr, fds.len());
        }
    }

    let sent = unsafe { libc::sendmsg(sock_fd, &raw const msg, 0) };
    if sent < 0 {
        return Err(io::Error::last_os_error());
    }
    if (sent as usize) != payload.len() {
        return Err(io::Error::new(
            io::ErrorKind::WriteZero,
            format!("partial sendmsg payload: {sent}/{}", payload.len()),
        ));
    }
    Ok(())
}

/// Receives a byte payload and any attached `SCM_RIGHTS` file descriptors as safe `OwnedFd`s.
pub fn recv_fds_with_payload(
    sock_fd: RawFd,
    max_payload_bytes: usize,
) -> io::Result<(Vec<u8>, Vec<OwnedFd>)> {
    let mut buf = vec![0u8; max_payload_bytes.max(1)];
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr().cast::<libc::c_void>(),
        iov_len: buf.len(),
    };

    let max_fds_bytes = MAX_PASSED_FDS * std::mem::size_of::<RawFd>();
    let cmsg_space = unsafe { libc::CMSG_SPACE(max_fds_bytes as libc::c_uint) as usize };
    let mut cmsg_storage = vec![0u64; cmsg_space.div_ceil(8).max(1)];

    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &raw mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_storage.as_mut_ptr().cast::<libc::c_void>();
    msg.msg_controllen = cmsg_space as libc::socklen_t;

    let flags = {
        #[cfg(target_os = "macos")]
        {
            0
        }
        #[cfg(not(target_os = "macos"))]
        {
            libc::MSG_CMSG_CLOEXEC
        }
    };

    let n = unsafe { libc::recvmsg(sock_fd, &raw mut msg, flags) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    buf.truncate(n as usize);

    let mut received_fds = Vec::new();
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&raw const msg);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let header_len = libc::CMSG_LEN(0) as usize;
                let total_len = (*cmsg).cmsg_len as usize;
                if total_len >= header_len {
                    let fd_count = (total_len - header_len) / std::mem::size_of::<RawFd>();
                    let data_ptr = libc::CMSG_DATA(cmsg).cast::<RawFd>();
                    for i in 0..fd_count {
                        let fd = std::ptr::read_unaligned(data_ptr.add(i));
                        let _ = libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                        received_fds.push(OwnedFd::from_raw_fd(fd));
                    }
                }
            }
            cmsg = libc::CMSG_NXTHDR(&raw const msg, cmsg);
        }
    }

    if (msg.msg_flags & libc::MSG_CTRUNC) != 0 {
        // Dropping `received_fds` here closes any partially installed FDs cleanly!
        drop(received_fds);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "ancillary SCM_RIGHTS control buffer truncated (MSG_CTRUNC)",
        ));
    }

    Ok((buf, received_fds))
}
