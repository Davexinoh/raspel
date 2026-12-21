//! Common local transaction primitives. Writers lock a stable inode, never
//! the snapshot itself, because a successful transaction replaces it.
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
};

pub fn create(dir: &Path) -> io::Result<File> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    let lock = File::create_new(dir.join("session.lock"))?;
    lock.lock()?;
    Ok(lock)
}

pub fn lock(dir: &Path) -> io::Result<File> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join("session.lock"))?;
    lock.lock()?;
    Ok(lock)
}

pub fn replace(
    dir: &Path,
    name: &str,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let tmp = dir.join(format!(".pending-{}", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let result = (|| {
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, dir.join(name))?;
        #[cfg(unix)]
        File::open(dir)?.sync_all().map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("snapshot replaced but directory sync failed, check status: {e}"),
            )
        })?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn failed_write_preserves_old_snapshot() {
        let dir = std::env::temp_dir().join(format!("raspel-write-{}", std::process::id()));
        let _lock = create(&dir).unwrap();
        replace(&dir, "state", |file| file.write_all(b"prior")).unwrap();
        assert!(replace(&dir, "state", |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("injected write failure"))
        })
        .is_err());
        assert_eq!(fs::read(dir.join("state")).unwrap(), b"prior");
        fs::remove_dir_all(dir).unwrap();
    }
    // Terminate a real child process without running destructors on either
    // side of the replacement. This simulates process death, not power loss.
    #[cfg(unix)]
    #[test]
    fn interrupted_publication_recovers_whole_snapshots() {
        use std::{env, process};
        const CHILD: &str = "RASPEL_STORAGE_TEST_CHILD";
        if let Ok(point) = env::var(CHILD) {
            let dir = env::current_dir().unwrap();
            let _lock = lock(&dir).unwrap();
            replace(&dir, "state", |file| {
                file.write_all(b"charged + message")?;
                if point == "before" {
                    file.sync_all()?;
                    process::exit(71);
                }
                Ok(())
            })
            .unwrap();
            process::exit(72);
        }
        let dir = env::temp_dir().join(format!("raspel-death-{}", process::id()));
        drop(create(&dir).unwrap());
        replace(&dir, "state", |file| file.write_all(b"prior")).unwrap();
        for (stage, code, expected) in [("before", 71, "prior"), ("after", 72, "charged + message")]
        {
            let result = process::Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "storage::tests::interrupted_publication_recovers_whole_snapshots",
                ])
                .env(CHILD, stage)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(code));
            let _lock = lock(&dir).unwrap();
            assert_eq!(fs::read_to_string(dir.join("state")).unwrap(), expected);
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
