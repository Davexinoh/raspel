//! Local reference monitor. The caller is a trusted host. Untrusted Raspel
//! source has no filesystem or transport operations. Only read emits values.
use super::{
    eval::{self, Mail},
    parser, policy, read, session, storage, Result, USAGE,
};
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::Path,
};

const STATE: &str = "state.rruntime";
// Bump on incompatible semantics as well as incompatible encodings. Old
// approvals cannot be used with a different interpretation of a program.
const MAGIC: &str = "raspel-runtime-v1";

struct Operation {
    id: String,
    source: String,
    // Number of prior commits when this exact source was approved.
    at: usize,
    keep: bool,
    mail: Option<Mail>,
}

struct State {
    rules: String,
    inputs: String,
    // Committed entries stay in commit order. Prepared entries carry no mail.
    ops: Vec<Operation>,
}

fn invalid() -> String {
    "invalid or incomplete runtime snapshot".into()
}

fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

struct Reader<'a>(&'a str);
impl<'a> Reader<'a> {
    fn line(&mut self) -> Result<&'a str> {
        let (line, rest) = self.0.split_once('\n').ok_or_else(invalid)?;
        self.0 = rest;
        Ok(line)
    }
    fn number(&mut self) -> Result<usize> {
        self.line()?.parse().map_err(|_| invalid())
    }
    fn text(&mut self) -> Result<String> {
        let n = self.number()?;
        let (value, rest) = self.0.split_at_checked(n).ok_or_else(invalid)?;
        self.0 = rest;
        Ok(value.to_owned())
    }
}

impl State {
    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        fn frame(out: &mut impl Write, s: &str) -> io::Result<()> {
            writeln!(out, "{}", s.len())?;
            out.write_all(s.as_bytes())
        }
        writeln!(out, "{MAGIC}")?;
        frame(out, &self.rules)?;
        frame(out, &self.inputs)?;
        writeln!(out, "{}", self.ops.len())?;
        for op in &self.ops {
            writeln!(out, "{}\n{}\n{}", op.id, op.at, op.keep)?;
            frame(out, &op.source)?;
            // Every program has at least one slot, even if absent.
            writeln!(out, "{}", op.mail.as_ref().map_or(0, Mail::len))?;
            if let Some(mail) = &op.mail {
                for (recipient, records) in mail {
                    frame(out, recipient)?;
                    frame(out, records)?;
                }
            }
        }
        Ok(())
    }

    fn decode(data: &str) -> Result<Self> {
        let mut r = Reader(data);
        if r.line()? != MAGIC {
            return Err(invalid());
        }
        let rules = r.text()?;
        let inputs = r.text()?;
        let mut ops = Vec::new();
        let mut ids = HashSet::new();
        let mut generation = 0;
        for _ in 0..r.number()? {
            let id = r.line()?;
            if !valid_id(id) || !ids.insert(id) {
                return Err(invalid());
            }
            let at = r.number()?;
            let keep = r.line()?.parse().map_err(|_| invalid())?;
            let source = r.text()?;
            let mut mail = Mail::new();
            for _ in 0..r.number()? {
                let recipient = r.text()?;
                let records = r.text()?;
                if !records.ends_with('\n') || mail.insert(recipient, records).is_some() {
                    return Err(invalid());
                }
            }
            let mail = if mail.is_empty() {
                if at > generation {
                    return Err(invalid());
                }
                None
            } else {
                if at != generation {
                    return Err(invalid());
                }
                generation += 1;
                Some(mail)
            };
            ops.push(Operation {
                id: id.into(),
                at,
                keep,
                source,
                mail,
            });
        }
        if !r.0.is_empty() {
            return Err(invalid());
        }
        Ok(Self { rules, inputs, ops })
    }

    fn generation(&self) -> usize {
        self.ops.iter().filter(|op| op.mail.is_some()).count()
    }

    fn save(&self, dir: &Path) -> Result<()> {
        storage::replace(dir, STATE, |out| self.write(out))
            .map_err(|e| format!("runtime commit: {e}"))
    }

    fn publish(&mut self, dir: &Path, mut op: Operation, prepare: bool) -> Result<bool> {
        let id = op.id.clone();
        if !prepare {
            // Evaluate the pinned source, never a second read of the caller's
            // path. Evaluation has no visible effects before the atomic save.
            let (mut graph, mut contract) = policy::parse(&self.rules)?;
            contract.link(&mut graph, parser(&op.source)?.program()?)?;
            op.mail = Some(eval::execute(&graph, &contract, &self.inputs)?);
        }
        self.ops.push(op);
        self.save(dir)?;
        eprintln!("{} {id}", if prepare { "PREPARED" } else { "COMMITTED" });
        Ok(true)
    }
}

// Everything a proof can depend on except the immutable requested source.
// Drop the snapshot (including inputs) before starting the solver.
#[derive(PartialEq)]
struct Basis {
    at: usize,
    rules: String,
    history: Vec<String>,
}

impl Basis {
    fn from_state(state: &State) -> Self {
        Self {
            at: state.generation(),
            rules: state.rules.clone(),
            history: state
                .ops
                .iter()
                .filter(|op| op.mail.is_some() && op.keep)
                .map(|op| op.source.clone())
                .collect(),
        }
    }

    fn authorize(&self, source: &str) -> Result<(bool, bool)> {
        session::check_sources(
            &self.rules,
            self.history.iter().map(String::as_str),
            Some(source),
            false,
            false,
            false,
        )
    }
}

fn load(dir: &Path) -> Result<(fs::File, State)> {
    #[cfg(unix)]
    private(dir, true)?;
    let lock = storage::lock(dir).map_err(|e| format!("cannot lock runtime: {e}"))?;
    let path = dir.join(STATE);
    #[cfg(unix)]
    private(&path, false)?;
    let data = fs::read_to_string(path).map_err(|e| format!("runtime snapshot: {e}"))?;
    Ok((lock, State::decode(&data)?))
}

fn submit(dir: &Path, id: &str, source: Option<String>, prepare: bool) -> Result<bool> {
    if !valid_id(id) {
        return Err("invalid operation ID".into());
    }
    let mut approval: Option<(Basis, bool)> = None;
    let mut tries = 0;
    loop {
        let (lock, mut state) = load(dir)?;
        if let Some(i) = state.ops.iter().position(|op| op.id == id) {
            let old = &state.ops[i];
            if source.as_ref().is_some_and(|s| s != &old.source) {
                return Err("operation ID already bound to another program".into());
            }
            if old.mail.is_some() {
                eprintln!("ALREADY COMMITTED {id}");
                return Ok(true);
            }
            if old.at != state.generation() {
                return Err("stale approval: history advanced, submit under a new ID".into());
            }
            if prepare {
                eprintln!("ALREADY PREPARED {id}");
                return Ok(true);
            }
            let op = state.ops.remove(i);
            return state.publish(dir, op, false);
        }
        let src = source.as_deref().ok_or("unknown operation ID")?;
        let basis = Basis::from_state(&state);
        if let Some((proved, keep)) = approval.take() {
            if proved == basis {
                let op = Operation {
                    id: id.into(),
                    source: src.to_owned(),
                    at: basis.at,
                    keep,
                    mail: None,
                };
                return state.publish(dir, op, prepare);
            }
        }
        // A slow solver must not block a prepared commit or a mailbox read.
        // On return we must compare the exact proof context under the lock.
        drop(state);
        drop(lock);
        if tries == 3 {
            return Err("history changed repeatedly, retry submission".into());
        }
        tries += 1;
        let (allowed, keep) = basis.authorize(src)?;
        if !allowed {
            eprintln!("DENIED | no release committed");
            return Ok(false);
        }
        approval = Some((basis, keep));
    }
}

fn init(policy_path: &str, dir: &Path) -> Result<bool> {
    let rules = read(policy_path)?;
    let (graph, contract) = policy::parse(&rules)?;
    let inputs = io::read_to_string(io::stdin()).map_err(|_| "expected UTF-8 input")?;
    eval::execute(&graph, &contract, &inputs)?;
    let state = State {
        rules,
        inputs,
        ops: vec![],
    };
    let _lock = storage::create(dir)
        .map_err(|e| format!("runtime requires a new private directory: {e}"))?;
    state.save(dir)?;
    eprintln!("INITIALIZED | fixed inputs, local plaintext storage");
    Ok(true)
}

#[cfg(unix)]
fn private(path: &Path, directory: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let m = fs::symlink_metadata(path).map_err(|e| format!("runtime metadata: {e}"))?;
    if !(if directory { m.is_dir() } else { m.is_file() }) || m.permissions().mode() & 0o077 != 0 {
        return Err("runtime requires private local files and directory".into());
    }
    Ok(())
}

pub fn driver(args: &[String]) -> Result<bool> {
    if !cfg!(unix) {
        return Err("local runtime requires Unix private file modes".into());
    }
    if let [cmd, p, d] = args {
        if cmd == "init" {
            return init(p, Path::new(d));
        }
    }
    let [cmd, dir, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    let dir = Path::new(dir);
    match (cmd.as_str(), rest) {
        ("prepare" | "run", [id, path]) => {
            return submit(dir, id, Some(read(path)?), cmd == "prepare")
        }
        ("commit", [id]) => return submit(dir, id, None, false),
        _ => {}
    }
    let (lock, state) = load(dir)?;
    match (cmd.as_str(), rest) {
        ("status", []) => {
            let generation = state.generation();
            let prepared = state
                .ops
                .iter()
                .filter(|o| o.mail.is_none() && o.at == generation)
                .count();
            let stale = state.ops.len() - generation - prepared;
            eprintln!("RUNTIME | committed={generation} prepared={prepared} stale={stale}");
            Ok(true)
        }
        ("read", [id, recipient]) => {
            let records = state
                .ops
                .iter()
                .find(|o| o.id == *id)
                .and_then(|op| op.mail.as_ref())
                .and_then(|m| m.get(recipient))
                .ok_or("no committed records for this operation and recipient")?;
            // Finish a possible post-rename recovery before making data visible.
            fs::File::open(dir)
                .and_then(|f| f.sync_all())
                .map_err(|e| e.to_string())?;
            drop(lock);
            io::stdout()
                .lock()
                .write_all(records.as_bytes())
                .map_err(|e| e.to_string())?;
            Ok(true)
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_is_framed_and_fails_on_truncation() {
        let state = State {
            inputs: "αβ\n".into(),
            rules: "rules\n".into(),
            ops: vec![
                Operation {
                    id: "accepted".into(),
                    source: "program\n".into(),
                    at: 0,
                    keep: true,
                    mail: Some(Mail::from([("a".into(), "false\nabsent\n".into())])),
                },
                Operation {
                    id: "candidate".into(),
                    source: "second".into(),
                    at: 1,
                    keep: false,
                    mail: None,
                },
            ],
        };
        let mut bytes = Vec::new();
        state.write(&mut bytes).unwrap();
        let data = String::from_utf8(bytes).unwrap();
        let recovered = State::decode(&data).unwrap();
        assert_eq!(recovered.inputs, state.inputs);
        assert_eq!(recovered.generation(), 1);
        assert_eq!(recovered.ops[0].mail, state.ops[0].mail);
        assert!(recovered.ops[1].mail.is_none());
        for (i, _) in data.char_indices() {
            assert!(State::decode(&data[..i]).is_err());
        }
        assert!(State::decode(&data.replace("candidate", "accepted")).is_err());
        assert!(State::decode(&(data + "trailing")).is_err());
    }
}
