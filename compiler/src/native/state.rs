//! Checked, explicitly public state transitions. A program has one writable
//! program-owned account. No CPI, raw pointer, wallet or private host import.
mod ast;
mod bounded;
mod evm;
mod evm_facts;
mod lower;
mod opt;
mod wide;
use crate::Result;
use std::{collections::HashMap, fs, io, path::Path};

#[derive(Default)]
struct Code {
    text: Vec<u8>,
    labels: HashMap<String, usize>,
    fixups: Vec<(usize, String)>,
    next: usize,
}

impl Code {
    fn emit(&mut self, op: u8, dst: u8, src: u8, off: i16, imm: i32) {
        self.text.extend([op, dst | (src << 4)]);
        self.text.extend(off.to_le_bytes());
        self.text.extend(imm.to_le_bytes());
    }
    fn mov(&mut self, dst: u8, src: u8) {
        if dst != src {
            self.emit(0xbf, dst, src, 0, 0);
        }
    }
    fn imm(&mut self, dst: u8, n: u64) {
        if short(n) {
            self.emit(0xb7, dst, 0, 0, n as i32);
        } else {
            self.emit(0x18, dst, 0, 0, n as i32);
            self.emit(0, 0, 0, 0, (n >> 32) as i32);
        }
    }
    fn fresh(&mut self) -> String {
        self.next += 1;
        format!("branch_{}", self.next)
    }
    fn label(&mut self, name: &str) {
        assert!(
            self.labels
                .insert(name.to_string(), self.text.len())
                .is_none(),
            "duplicate internal label {name}"
        );
    }
    fn jump(&mut self, op: u8, dst: u8, src: u8, imm: i32, target: &str) {
        self.fixups.push((self.text.len(), target.to_string()));
        self.emit(op, dst, src, 0, imm);
    }
    fn call(&mut self, target: &str) {
        self.jump(0x85, 0, 1, 0, target);
    }
    fn finish(mut self) -> Result<Vec<u8>> {
        if self.text.len() > 1_000_000 {
            return Err("sBPF program too large".into());
        }
        for (at, name) in self.fixups {
            let to = *self
                .labels
                .get(&name)
                .ok_or_else(|| format!("missing internal label {name}"))?;
            let relative = (to as i32 - at as i32) / 8 - 1;
            if self.text[at] == 0x85 {
                self.text[at + 4..at + 8].copy_from_slice(&relative.to_le_bytes());
            } else {
                let distance = i16::try_from(relative).map_err(|_| "sBPF branch too long")?;
                self.text[at + 2..at + 4].copy_from_slice(&distance.to_le_bytes());
            }
        }
        Ok(super::sbpf::elf(&self.text))
    }
}

fn short(n: u64) -> bool {
    n as i32 as u64 == n
}

fn install(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path.with_file_name(format!(".raspel-state-{}", std::process::id()));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let temp = dir.join("artifact");
    let done = fs::write(&temp, data).and_then(|_| fs::hard_link(&temp, path));
    let _ = fs::remove_file(temp);
    let _ = fs::remove_dir(dir);
    done.map_err(|e| format!("cannot create output: {e}"))
}

// The only writer is the creating address (including a factory if used).
// Keep the controller in a reserved slot after the declared U64 fields.
fn creation(contract: &ast::Contract) -> Result<Vec<u8>> {
    let runtime = evm::runtime(contract)?;
    let [hi, lo] = (contract.fields.len() as u16).to_be_bytes();
    let [lh, ll] = u16::try_from(runtime.len())
        .map_err(|_| "EVM code too large")?
        .to_be_bytes();
    let mut code = vec![
        0x34, 0x15, 0x60, 9, 0x57, 0x60, 0, 0x80, 0xfd, 0x5b, // check CALLVALUE
        0x33, 0x61, hi, lo, 0x55, // SSTORE(controller, CALLER)
        0x61, lh, ll, 0x80, 0x60, 0, 0x60, 0, 0x39, // CODECOPY
        0x60, 0, 0xf3, // RETURN(0, len)
    ];
    code[20] = code.len() as u8;
    code.extend(runtime);
    Ok(code)
}

pub(crate) fn driver(args: &[String]) -> Result<bool> {
    let (path, output) = match args {
        [cmd, p, flag, out] if matches!(cmd.as_str(), "build" | "evm") && flag == "-o" => {
            (p, Some(out))
        }
        [cmd, p] if cmd == "eval" => (p, None),
        _ => return Err(crate::USAGE.into()),
    };
    let source = crate::read(path)?;
    let contract = ast::parse(&source).map_err(|e| crate::diagnostic(path, &source, e))?;
    if let Some(name) = output {
        if args[0] == "evm" {
            let artifact = creation(&contract)?;
            install(Path::new(name), &artifact)?;
            println!(
                "EVM | public_inputs={} storage_fields={} creation_bytes={} checked=U64",
                contract.inputs.len(),
                contract.fields.len(),
                artifact.len()
            );
            return Ok(true);
        }
        let artifact = lower::generate(&contract)?;
        install(Path::new(name), &artifact)?;
        println!(
            "SBPF | v3 public_inputs={} account_bytes={} elf_bytes={} checked=U64",
            contract.inputs.len(),
            contract.fields.len() * 8,
            artifact.len()
        );
        return Ok(true);
    }
    let line = io::read_to_string(io::stdin()).map_err(|_| "expected decimal public words")?;
    let values = line
        .split_whitespace()
        .map(|s| s.parse::<u64>().map_err(|_| "expected U64"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if values.len() != contract.inputs.len() + contract.fields.len() {
        return Err("expected all instruction words followed by the account words".into());
    }
    let (inputs, prior) = values.split_at(contract.inputs.len());
    match ast::evaluate(&contract, inputs, prior) {
        Ok(words) => {
            println!(
                "{}",
                words
                    .iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            Ok(true)
        }
        Err(_) => {
            eprintln!("REJECTED | no account update");
            Ok(false)
        }
    }
}
