//! Fixed-size duplex exchange over two anonymous pipes. Every read, write
//! and wait uses the same deadline, even when the peer stops cooperating.
use super::READY;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| io::ErrorKind::TimedOut.into())
}

fn nonblocking(pipe: &impl AsRawFd) -> io::Result<()> {
    let fd = pipe.as_raw_fd();
    // SAFETY: the pipe stays open for both calls. Preserve all other flags.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn transfer(
    fd: i32,
    events: i16,
    deadline: Instant,
    mut op: impl FnMut() -> io::Result<usize>,
) -> io::Result<usize> {
    let mut pfd = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    loop {
        let ms = remaining(deadline)?.as_millis().max(1) as i32;
        // SAFETY: one initialized pollfd remains live for the duration of poll.
        let rc = unsafe { libc::poll(&mut pfd, 1, ms) };
        if rc == 0 {
            continue;
        }
        let result = if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            op()
        };
        match result {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) =>
            {
                continue
            }
            other => return other,
        }
    }
}

fn communicate(
    child: &mut Child,
    request: &[u8],
    reply: &mut [u8],
    deadline: Instant,
    stage: &mut &'static str,
) -> io::Result<()> {
    let mut tx = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
    let mut rx = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
    nonblocking(&tx)?;
    nonblocking(&rx)?;
    let mut read =
        |buf: &mut [u8]| transfer(rx.as_raw_fd(), libc::POLLIN, deadline, || rx.read(buf));
    let mut receive = |mut dst: &mut [u8]| -> io::Result<()> {
        while !dst.is_empty() {
            let n = read(dst)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            dst = &mut dst[n..];
        }
        Ok(())
    };
    let mut ready = [0; READY.len()];
    *stage = "readiness";
    receive(&mut ready)?;
    if &ready != READY {
        return Err(io::ErrorKind::InvalidData.into());
    }
    *stage = "request";
    let mut src = request;
    while !src.is_empty() {
        let n = transfer(tx.as_raw_fd(), libc::POLLOUT, deadline, || tx.write(src))?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        src = &src[n..];
    }
    drop(tx);
    *stage = "reply";
    receive(reply)?;
    *stage = "end-of-stream";
    if read(&mut [0])? != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    *stage = "exit";
    loop {
        let left = remaining(deadline)?;
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(io::ErrorKind::InvalidData.into())
            };
        }
        std::thread::sleep(left.min(Duration::from_millis(1)));
    }
}

// Retain only a supervisor-defined stage and an OS error category.
// Raw OS errors can include paths. The child controls its own bytes.
fn failure(stage: &'static str, error: io::Error) -> io::Error {
    let kind = error.kind();
    io::Error::new(kind, format!("{stage} {kind:?}"))
}

pub(super) fn run(
    cmd: &mut Command,
    request: &[u8],
    reply: &mut [u8],
    timeout: Duration,
) -> io::Result<()> {
    let mut child = cmd
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| failure("spawn", e))?;
    let mut stage = "pipes";
    let result = communicate(
        &mut child,
        request,
        reply,
        Instant::now() + timeout,
        &mut stage,
    );
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result.map_err(|e| failure(stage, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Stand-in peers exercise the real pipes and child process lifecycle.
    // Only tests can provide a command other than the current executable.
    fn peer(script: &str, request: &[u8], ms: u64) -> io::Result<[u8; 4]> {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", script]);
        let mut reply = [0; 4];
        run(&mut cmd, request, &mut reply, Duration::from_millis(ms))?;
        Ok(reply)
    }

    #[test]
    fn requires_ready_exact_length_eof_and_clean_exit() {
        assert_eq!(
            peer("printf RDY1; read x; printf OK01", b"test\n", 2000).unwrap(),
            *b"OK01"
        );
        for (script, expected) in [
            ("printf BAD1OK01", "readiness InvalidData"),
            ("printf RDY1OK", "reply UnexpectedEof"),
            ("printf RDY1OK01X", "end-of-stream InvalidData"),
            ("printf RDY1OK01; exit 1", "exit InvalidData"),
            ("exit 0", "readiness UnexpectedEof"),
        ] {
            assert_eq!(peer(script, b"", 2000).unwrap_err().to_string(), expected);
        }
    }

    #[test]
    fn diagnostics_exclude_paths_and_request_data() {
        let mut cmd = Command::new("/nonexistent/raspel-private-path");
        let error = run(
            &mut cmd,
            b"private-frame",
            &mut [0; 4],
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "spawn NotFound");
    }

    #[test]
    fn deadline_covers_startup_backpressure_reply_and_exit() {
        for (script, stage) in [
            ("kill -STOP $$", "readiness"),
            ("printf RDY1; kill -STOP $$", "request"),
            ("printf RDY1; read x; kill -STOP $$", "reply"),
            ("printf RDY1OK01; kill -STOP $$", "end-of-stream"),
            ("printf RDY1OK01; exec 1>&-; kill -STOP $$", "exit"),
        ] {
            let req = if stage == "request" {
                vec![1; 132_000]
            } else {
                vec![]
            };
            let error = peer(script, &req, 150).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{script}");
            assert_eq!(error.to_string(), format!("{stage} TimedOut"));
        }
    }
}
