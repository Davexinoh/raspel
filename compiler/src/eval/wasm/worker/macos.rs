//! Experimental macOS Seatbelt adapter. The system API is deprecated.
//! Run only in a fresh, single-threaded worker, before accepting any bytes.
use std::io;
use std::mem::size_of_val;
use std::net::TcpListener;

#[link(name = "sandbox")]
unsafe extern "C" {
    fn sandbox_init(profile: *const libc::c_char, flags: u64, error: *mut *mut libc::c_char)
        -> i32;
    fn sandbox_free_error(error: *mut libc::c_char);
}

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

// Use the kernel's live descriptor list. The soft descriptor limit could be
// lower than a previously opened descriptor. Refuse a potentially short list.
fn descriptors() -> io::Result<Vec<i32>> {
    let mut list = [libc::proc_fdinfo {
        proc_fd: -1,
        proc_fdtype: 0,
    }; 256];
    let capacity = size_of_val(&list);
    // SAFETY: this fixed allocation is writable for exactly capacity bytes.
    let n = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDLISTFDS,
            0,
            list.as_mut_ptr().cast(),
            capacity as i32,
        )
    };
    if n <= 0
        || n as usize >= capacity
        || !(n as usize).is_multiple_of(size_of::<libc::proc_fdinfo>())
    {
        return Err(denied());
    }
    Ok(list[..n as usize / size_of::<libc::proc_fdinfo>()]
        .iter()
        .map(|x| x.proc_fd)
        .collect())
}

fn limit(resource: libc::c_int, maximum: libc::rlim_t) -> io::Result<()> {
    let mut current = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: both calls receive properly sized, live rlimit values.
    unsafe {
        if libc::getrlimit(resource, &mut current) != 0 {
            return Err(io::Error::last_os_error());
        }
        let n = maximum.min(current.rlim_cur).min(current.rlim_max);
        let cap = libc::rlimit {
            rlim_cur: n,
            rlim_max: n,
        };
        if libc::setrlimit(resource, &cap) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn expect_denied<T>(result: io::Result<T>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        _ => Err(denied()),
    }
}

pub(super) fn restrict() -> io::Result<()> {
    if std::env::vars_os().next().is_some() {
        return Err(denied());
    }
    for fd in descriptors()? {
        // SAFETY: no Rust-owned descriptors above stderr exist at worker
        // startup. No other thread can race closure or reuse these numbers.
        if fd > 2 && unsafe { libc::close(fd) } != 0 {
            return Err(denied());
        }
    }
    let mut fds = descriptors()?;
    fds.sort_unstable();
    if fds != [0, 1, 2] {
        return Err(denied());
    }
    limit(libc::RLIMIT_CORE, 0)?;
    limit(libc::RLIMIT_FSIZE, 0)?;
    limit(libc::RLIMIT_CPU, 2)?;

    let mut error = std::ptr::null_mut();
    // SAFETY: the static profile is NUL-terminated. Release any diagnostic
    // with the matching system deallocator and never send it over IPC.
    unsafe {
        let rc = sandbox_init(
            c"(version 1)(deny default (with no-log))".as_ptr(),
            0,
            &mut error,
        );
        if !error.is_null() {
            sandbox_free_error(error);
        }
        if rc != 0 {
            return Err(denied());
        }
    }
    // A successful call alone is insufficient. Verify two independent
    // restrictions before the parent sends even the first request byte.
    expect_denied(std::fs::File::open("/bin/sh"))?;
    expect_denied(TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)))?;
    Ok(())
}
