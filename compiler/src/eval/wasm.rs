//! A closed, straight-line scalar Wasm backend. The host emits its own modules.
//! Rust owns input validation, grant binding, target selection and publication.
#[cfg(target_os = "macos")]
pub(crate) mod worker;
#[cfg(not(target_os = "macos"))]
pub(crate) mod worker {
    use super::{Result, Val};
    pub(crate) fn probe() -> Result<()> {
        Err("wasm-process requires the macOS sandbox".into())
    }
    pub(super) fn exchange(_: &[u8], _: &[Val], _: &mut [Val]) -> Result<()> {
        probe()
    }
}

use super::{Backend, Program, Result, Ty, Value};
use std::collections::BTreeMap;
use wasm_encoder::{
    CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction as I, Module,
    TypeSection, ValType::I64,
};
use wasmi::{Config, Engine, Linker, Store, Val};
use wasmparser::{Operator as Op, Parser, Payload};

const MAX_REGS: usize = 4096;
const MAX_INPUTS: usize = 128;
const MAX_SLOTS: usize = 64;
const MAX_BYTES: usize = 128 * 1024;
const FUEL: u64 = 100_000;
const EXPORT: &str = "evaluate";

// Text has only equality and selection. Assign IDs to live literals first,
// then live inputs. No text bytes, addresses or host handles cross the ABI.
#[derive(Default)]
struct Atoms<'a>(BTreeMap<&'a str, i64>);

impl<'a> Atoms<'a> {
    fn intern(&mut self, text: &'a str) -> i64 {
        let id = self.0.len() as i64;
        *self.0.entry(text).or_insert(id)
    }
    fn encode(&self, value: Value<'_>) -> Result<i64> {
        match value {
            Value::Int(n) => Ok(n),
            Value::Bool(b) => Ok(i64::from(b)),
            Value::Text(text) => self
                .0
                .get(text)
                .copied()
                .ok_or_else(|| "unknown Wasm text atom".into()),
        }
    }
}

struct Plan<'a> {
    bytes: Vec<u8>,
    args: Vec<usize>,
    atoms: Atoms<'a>,
}

fn lower(program: &Program) -> Result<Plan<'_>> {
    if program.releases.len() > MAX_SLOTS {
        return Err("Wasm release limit exceeded".into());
    }
    // Slice the graph from observed slots, excluding unrelated policy facts,
    // inputs and unused bindings. All edges refer to earlier registers.
    let mut live = vec![false; program.code.len()];
    for slot in &program.releases {
        live[slot.reg] = true;
        if let Some(tag) = slot.enabled {
            live[tag] = true;
        }
    }
    for (id, inst) in program.code.iter().enumerate().rev() {
        if live[id] {
            for &dep in &inst.args {
                live[dep] = true;
            }
        }
    }
    let count = live.iter().filter(|&&v| v).count();
    if count > MAX_REGS {
        return Err("Wasm register limit exceeded".into());
    }
    let mut locals = vec![0u32; live.len()];
    let mut args = vec![];
    for (id, inst) in program.code.iter().enumerate() {
        if live[id] && inst.op.starts_with("input ") {
            locals[id] = args.len() as u32;
            args.push(id);
        }
    }
    if args.len() > MAX_INPUTS {
        return Err("Wasm input limit exceeded".into());
    }
    let mut types = TypeSection::new();
    types
        .ty()
        .function(vec![I64; args.len()], vec![I64; program.releases.len() * 2]);
    let mut funcs = FunctionSection::new();
    funcs.function(0);
    let mut exports = ExportSection::new();
    exports.export(EXPORT, ExportKind::Func, 0);
    let mut body = Function::new([((count - args.len()) as u32, I64)]);
    let mut next = args.len() as u32;
    let mut atoms = Atoms::default();
    for (id, inst) in program.code.iter().enumerate() {
        if !live[id] || inst.op.starts_with("input ") {
            continue;
        }
        let arg = |n: usize| I::LocalGet(locals[inst.args[n]]);
        if let Some(raw) = inst.op.strip_prefix("const ") {
            let literal = match inst.ty {
                Ty::Bool => i64::from(raw == "true"),
                Ty::Int => raw.parse().map_err(|_| "invalid integer literal")?,
                Ty::Text => atoms.intern(&raw[1..raw.len() - 1]),
            };
            body.instruction(&I::I64Const(literal));
        } else if inst.op == "select" {
            body.instruction(&arg(1))
                .instruction(&arg(2))
                .instruction(&arg(0))
                .instruction(&I::I32WrapI64)
                .instruction(&I::Select);
        } else {
            body.instruction(&arg(0));
            if inst.op != "!" {
                body.instruction(&arg(1));
            }
            let op = match inst.op.as_str() {
                "!" => I::I64Eqz,
                "==" => I::I64Eq,
                "!=" => I::I64Ne,
                "<" => I::I64LtS,
                "<=" => I::I64LeS,
                ">" => I::I64GtS,
                ">=" => I::I64GeS,
                "&&" => I::I64And,
                "||" => I::I64Or,
                _ => return Err("unsupported Wasm instruction".into()),
            };
            body.instruction(&op);
            if !matches!(inst.op.as_str(), "&&" | "||") {
                body.instruction(&I::I64ExtendI32U);
            }
        }
        locals[id] = next;
        body.instruction(&I::LocalSet(next));
        next += 1;
    }
    for slot in &program.releases {
        let tag = slot
            .enabled
            .map_or(I::I64Const(1), |id| I::LocalGet(locals[id]));
        body.instruction(&tag)
            .instruction(&I::LocalGet(locals[slot.reg]));
    }
    body.instruction(&I::End);
    let mut code = CodeSection::new();
    code.function(&body);
    let mut m = Module::new();
    m.section(&types)
        .section(&funcs)
        .section(&exports)
        .section(&code);
    let bytes = m.finish();
    if bytes.len() > MAX_BYTES {
        return Err("Wasm byte limit exceeded".into());
    }
    Ok(Plan { bytes, args, atoms })
}

// Defense against accidental expansion of the emitter. Wasmi separately
// validates the complete module, function types and operand stack.
fn audit(bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_BYTES {
        return Err("Wasm byte limit exceeded".into());
    }
    let invalid = |_| "invalid Wasm module";
    let mut bodies = 0;
    for item in Parser::new(0).parse_all(bytes) {
        match item.map_err(invalid)? {
            Payload::Version {
                encoding: wasmparser::Encoding::Module,
                ..
            }
            | Payload::End(_) => {}
            Payload::TypeSection(s) if s.count() == 1 => {}
            Payload::FunctionSection(s) if s.count() == 1 => {}
            Payload::ExportSection(s) if s.count() == 1 => {
                let e = s
                    .into_iter()
                    .next()
                    .ok_or("missing Wasm export")?
                    .map_err(invalid)?;
                if e.name != EXPORT || e.kind != wasmparser::ExternalKind::Func || e.index != 0 {
                    return Err("unexpected Wasm export".into());
                }
            }
            Payload::CodeSectionStart { count: 1, .. } => {}
            Payload::CodeSectionEntry(body) => {
                bodies += 1;
                for local in body.get_locals_reader().map_err(invalid)? {
                    let (n, ty) = local.map_err(invalid)?;
                    if n as usize > MAX_REGS || ty != wasmparser::ValType::I64 {
                        return Err("invalid Wasm local".into());
                    }
                }
                for opcode in body.get_operators_reader().map_err(invalid)? {
                    match opcode.map_err(invalid)? {
                        Op::LocalGet { .. }
                        | Op::LocalSet { .. }
                        | Op::I64Const { .. }
                        | Op::Select
                        | Op::I32WrapI64
                        | Op::I64ExtendI32U
                        | Op::I64Eqz
                        | Op::I64Eq
                        | Op::I64Ne
                        | Op::I64LtS
                        | Op::I64LeS
                        | Op::I64GtS
                        | Op::I64GeS
                        | Op::I64And
                        | Op::I64Or
                        | Op::End => {}
                        _ => return Err("forbidden Wasm instruction".into()),
                    }
                }
            }
            _ => return Err("forbidden Wasm section".into()),
        }
    }
    if bodies != 1 {
        return Err("expected one Wasm function".into());
    }
    Ok(())
}

fn compile(bytes: &[u8]) -> Result<(Engine, wasmi::Module)> {
    audit(bytes)?;
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = wasmi::Module::new(&engine, bytes).map_err(|_| "Wasm validation failed")?;
    if module.imports().next().is_some() {
        return Err("forbidden Wasm import".into());
    }
    Ok((engine, module))
}

fn invoke(bytes: &[u8], args: &[Val], outputs: &mut [Val], fuel: u64) -> Result<()> {
    let (engine, module) = compile(bytes)?;
    let mut store = Store::new(&engine, ());
    store
        .set_fuel(fuel)
        .map_err(|_| "Wasm fuel configuration failed")?;
    let instance = Linker::<()>::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .map_err(|_| "Wasm instantiation failed")?;
    let evaluate = instance
        .get_func(&store, EXPORT)
        .ok_or("missing Wasm function")?;
    evaluate
        .call(&mut store, args, outputs)
        .map_err(|_| "Wasm execution failed or exhausted fuel".into())
}

pub(super) fn preflight(program: &Program, backend: Backend) -> Result<()> {
    let plan = lower(program)?;
    if backend == Backend::WasmProcess {
        return worker::exchange(&plan.bytes, &[], &mut []);
    }
    compile(&plan.bytes).map(|_| ())
}

pub(super) fn check<'a>(program: &'a Program, regs: &[Value<'a>], backend: Backend) -> Result<()> {
    let mut plan = lower(program)?;
    let mut args = Vec::with_capacity(plan.args.len());
    for &id in &plan.args {
        if let Value::Text(s) = regs[id] {
            plan.atoms.intern(s);
        }
        args.push(Val::I64(plan.atoms.encode(regs[id])?));
    }
    let mut results = vec![Val::I64(0); 2 * program.releases.len()];
    if backend == Backend::WasmProcess {
        worker::exchange(&plan.bytes, &args, &mut results)?;
    } else {
        invoke(&plan.bytes, &args, &mut results, FUEL)?;
    }
    compare(program, regs, &plan.atoms, &results)
}

fn compare(
    program: &Program,
    regs: &[Value<'_>],
    atoms: &Atoms<'_>,
    results: &[Val],
) -> Result<()> {
    if results.len() != 2 * program.releases.len() {
        return Err("invalid Wasm result arity".into());
    }
    for (slot, pair) in program.releases.iter().zip(results.chunks_exact(2)) {
        let tag = match slot.enabled {
            Some(r) => i64::from(regs[r].boolean()?),
            None => 1,
        };
        let payload = atoms.encode(regs[slot.reg])?;
        if pair[0].i64() != Some(tag) || pair[1].i64() != Some(payload) {
            return Err("Wasm result disagrees with reference execution".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parser, policy};

    #[test]
    fn closed_module_uses_only_live_inputs_and_no_text_bytes() {
        let (mut program, mut p) = policy::parse(
            "input unrelated: Int; input s: Text; assume unrelated > 3; observer r budget 1;",
        )
        .unwrap();
        p.link(
            &mut program,
            parser(r#"input s: Text; reveal s == "private-label" to r;"#)
                .unwrap()
                .program()
                .unwrap(),
        )
        .unwrap();
        let plan = lower(&program).unwrap();
        assert_eq!(plan.args, [p.inputs[1]]);
        assert_eq!(&plan.bytes[..4], b"\0asm");
        assert!(!plan.bytes.windows(13).any(|w| w == b"private-label"));
        let (_, module) = compile(&plan.bytes).unwrap();
        assert_eq!(module.imports().count(), 0);
        assert_eq!(module.exports().count(), 1);
        let mut out = vec![Val::I64(0); 2];
        assert!(invoke(&plan.bytes, &[Val::I64(0)], &mut out, 0).is_err());
        invoke(&plan.bytes, &[Val::I64(0)], &mut out, FUEL).unwrap();
        assert_eq!(out[1].i64(), Some(1));
    }

    #[test]
    fn compare_rejects_changed_tag_value_type_or_arity() {
        let program = parser("reveal true to a;").unwrap().program().unwrap();
        let atoms = Atoms::default();
        for values in [
            vec![Val::I64(0), Val::I64(1)],
            vec![Val::I64(1), Val::I64(0)],
            vec![Val::I64(1), Val::I32(1)],
            vec![],
        ] {
            assert!(compare(&program, &[Value::Bool(true)], &atoms, &values).is_err());
        }
    }

    #[test]
    fn audit_rejects_new_sections_and_unexpected_operations() {
        // Valid core sections outside Raspel's ABI must fail before linking.
        for section in [2u8, 4, 5, 6, 8, 9, 11] {
            let mut bytes = b"\0asm\x01\0\0\0".to_vec();
            bytes.extend([section, 1, 0]);
            assert_eq!(audit(&bytes).unwrap_err(), "forbidden Wasm section");
        }
        let mut f = Function::new([]);
        f.instruction(&I::Nop).instruction(&I::End);
        let mut code = CodeSection::new();
        code.function(&f);
        let mut module = Module::new();
        module.section(&code);
        assert_eq!(
            audit(&module.finish()).unwrap_err(),
            "forbidden Wasm instruction"
        );
        assert!(audit(&vec![0; MAX_BYTES + 1]).is_err());
    }

    #[test]
    fn text_ids_preserve_aliases_and_literal_equality() {
        let rules = "input a: Text; input b: Text; observer o budget 3;";
        let source = r#"input b: Text; input a: Text;
            reveal a == b to o;
            reveal a != "cat" to o;
            reveal if a == b { "same" } else { b } to o;"#;
        for (inputs, expected) in [
            ("cat\ncat\n", "true\nfalse\n\"same\"\n"),
            ("一\n一\n", "true\ntrue\n\"same\"\n"),
            ("cat\n一\n", "false\nfalse\n\"一\"\n"),
            ("\ncat\n", "false\ntrue\n\"cat\"\n"),
        ] {
            let (mut program, mut p) = policy::parse(rules).unwrap();
            p.link(&mut program, parser(source).unwrap().program().unwrap())
                .unwrap();
            let mail =
                super::super::execute(&program, &p, inputs, super::super::Backend::Wasm).unwrap();
            assert_eq!(mail["o"], expected);
        }
    }
}
