//! Persistent symbolic analysis of a fixed sequence of deterministic programs.
//! The session belongs to the trusted checker. It contains source, never runtime inputs.
use super::{parser, policy, read, symbolic, Result, USAGE};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::Path,
};

const MAGIC: &str = "raspel-session-v1";
const STATE: &str = "history.rsession";

#[derive(Debug, PartialEq)]
struct History {
    math_int: bool,
    policy: String,
    steps: u64,
    retained: Vec<String>,
}

fn invalid() -> String {
    "invalid or incomplete session snapshot".into()
}

impl History {
    // Each source is framed by byte length, so comments, Unicode and nested
    // declarations cannot introduce a new entry or alter the session mode.
    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        writeln!(out, "{MAGIC}")?;
        writeln!(out, "{}", if self.math_int { "math" } else { "i64" })?;
        writeln!(out, "{}\n{}", self.steps, self.retained.len())?;
        for source in std::iter::once(&self.policy).chain(&self.retained) {
            writeln!(out, "{}", source.len())?;
            out.write_all(source.as_bytes())?;
        }
        Ok(())
    }

    fn decode(mut data: &str) -> Result<Self> {
        fn line<'a>(data: &mut &'a str) -> Result<&'a str> {
            let (value, rest) = data.split_once('\n').ok_or_else(invalid)?;
            *data = rest;
            Ok(value)
        }
        fn source(data: &mut &str) -> Result<String> {
            let len: usize = line(data)?.parse().map_err(|_| invalid())?;
            let (src, rest) = data.split_at_checked(len).ok_or_else(invalid)?;
            *data = rest;
            Ok(src.to_owned())
        }
        if line(&mut data)? != MAGIC {
            return Err(invalid());
        }
        let math_int = match line(&mut data)? {
            "math" => true,
            "i64" => false,
            _ => return Err(invalid()),
        };
        let steps: u64 = line(&mut data)?.parse().map_err(|_| invalid())?;
        let n: u64 = line(&mut data)?.parse().map_err(|_| invalid())?;
        if n > steps {
            return Err(invalid());
        }
        let policy = source(&mut data)?;
        let mut retained = vec![];
        for _ in 0..n {
            retained.push(source(&mut data)?);
        }
        if !data.is_empty() {
            return Err(invalid());
        }
        Ok(Self {
            math_int,
            policy,
            steps,
            retained,
        })
    }

    fn report(&self) {
        println!(
            "SESSION | accepted={} retained={}",
            self.steps,
            self.retained.len()
        );
    }

    fn check(&self, proposal: Option<&str>, measure: bool) -> Result<(bool, bool)> {
        let (mut graph, mut contract) = policy::parse(&self.policy)?;
        for (i, source) in self.retained.iter().enumerate() {
            let step = parser(source)?.program()?;
            contract
                .link(&mut graph, step)
                .map_err(|e| format!("history entry {}: {e}", i + 1))?;
        }
        let mut keep = false;
        if let Some(source) = proposal {
            let prior: Vec<_> = contract.scopes.iter().map(|s| s.trace.len()).collect();
            let size = (graph.code.len(), graph.releases.len());
            contract.link(&mut graph, parser(source)?.program()?)?;
            keep = symbolic::refines_history(&graph, &contract, self.math_int, &prior, measure)?;
            if !keep {
                // The old trace has exactly the same equality classes in every
                // scope. Recheck that smaller representative, even on a replay.
                for (scope, n) in contract.scopes.iter_mut().zip(prior) {
                    scope.trace.truncate(n);
                    scope.gates.retain(|gate| gate.prefix < n);
                }
                graph.code.truncate(size.0);
                graph.releases.truncate(size.1);
            }
        }
        Ok((symbolic::prove(&graph, &contract, self.math_int)?, keep))
    }

    fn save(&self, dir: &Path) -> io::Result<()> {
        let tmp = dir.join(format!(".pending-{}", std::process::id()));
        let mut file = File::create_new(&tmp)?;
        let result = (|| {
            self.write(&mut file)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, dir.join(STATE))?;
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
}

fn init(policy: &str, dir: &Path, math_int: bool) -> Result<bool> {
    let history = History {
        policy: read(policy)?,
        math_int,
        steps: 0,
        retained: vec![],
    };
    history.check(None, false)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|e| format!("session requires a new directory: {e}"))?;
    let lock = File::create_new(dir.join("session.lock")).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    history.save(dir).map_err(|e| e.to_string())?;
    history.report();
    Ok(true)
}

fn visit(dir: &Path, proposal: Option<String>, measure: bool) -> Result<bool> {
    // The lock has its own stable inode. Hold it across read, verification and
    // atomic replacement, so concurrent writers cannot both spend the same budget.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join("session.lock"))
        .map_err(|e| format!("cannot open session: {e}"))?;
    lock.lock().map_err(|e| e.to_string())?;
    let data =
        fs::read_to_string(dir.join(STATE)).map_err(|e| format!("cannot read session: {e}"))?;
    let mut history = History::decode(&data)?;
    let (allowed, keep) = history.check(proposal.as_deref(), measure)?;
    if !allowed {
        println!("REJECTED | state unchanged");
        return Ok(false);
    }
    if let Some(source) = proposal {
        history.steps = history
            .steps
            .checked_add(1)
            .ok_or("session counter overflow")?;
        if keep {
            history.retained.push(source);
        }
        history
            .save(dir)
            .map_err(|e| format!("cannot commit session: {e}"))?;
        println!("COMMITTED");
    }
    history.report();
    Ok(true)
}

pub fn driver(args: &[String]) -> Result<bool> {
    match args {
        [cmd, p, d] if cmd == "init" => init(p, Path::new(d), false),
        [cmd, flag, p, d] if cmd == "init" && flag == "--math-int" => init(p, Path::new(d), true),
        [cmd, d] if cmd == "status" => visit(Path::new(d), None, false),
        [cmd, d, s] if cmd == "step" => visit(Path::new(d), Some(read(s)?), false),
        [cmd, flag, d, s] if cmd == "step" && flag == "--measure" => {
            visit(Path::new(d), Some(read(s)?), true)
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_frames_round_trip_and_reject_partial_writes() {
        let h = History {
            math_int: true,
            policy: "# α\n12\n".into(),
            steps: 5,
            retained: vec!["# 🙂".into(), "reveal true to a;".into()],
        };
        let mut bytes = Vec::new();
        h.write(&mut bytes).unwrap();
        let data = String::from_utf8(bytes).unwrap();
        assert_eq!(History::decode(&data).unwrap(), h);
        for (i, _) in data.char_indices() {
            assert!(History::decode(&data[..i]).is_err());
        }
        assert!(History::decode(&(data + "extra")).is_err());
    }
}
