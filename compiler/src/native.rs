//! Native lowering after symbolic checks. No host calls are available to the DSL.
use super::{policy::Policy, Inst, Program, Result, Ty};
use std::{
    fmt::Write as _,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn expr(i: &Inst) -> String {
    if let Some(s) = i.op.strip_prefix("const ") {
        return if i.ty == Ty::Int {
            format!("{s}i64")
        } else {
            s.to_string()
        };
    }
    let arg = |j: usize| format!("r{}", i.args[j]);
    match i.op.as_str() {
        "select" => format!("if {} {{ {} }} else {{ {} }}", arg(0), arg(1), arg(2)),
        "!" => format!("!{}", arg(0)),
        op => format!("{} {op} {}", arg(0), arg(1)),
    }
}

fn generate(program: &Program, policy: &Policy) -> String {
    let mut code = String::from(
        r#"#![allow(unused_variables)]
fn fail()->!{eprintln!("Input outside the model"); std::process::exit(2)}
fn main(){
    let input = std::io::read_to_string(std::io::stdin()).unwrap_or_else(|_|fail());
    let fields: Vec<&str>=input.lines().collect();
"#,
    );
    writeln!(
        code,
        "if fields.len() != {} {{ fail() }}",
        policy.inputs.len()
    )
    .unwrap();
    for (idx, &r) in policy.inputs.iter().enumerate() {
        let suffix = match program.code[r].ty {
            Ty::Bool => ".parse::<bool>().unwrap_or_else(|_|fail())",
            Ty::Int => ".parse::<i64>().unwrap_or_else(|_|fail())",
            Ty::Text => "",
        };
        writeln!(code, "let r{r}=fields[{idx}]{suffix};").unwrap();
    }
    for (id, i) in program.code.iter().enumerate() {
        if !i.op.starts_with("input ") {
            writeln!(code, "let r{id}={};", expr(i)).unwrap();
        }
    }
    for r in &policy.assumptions {
        writeln!(code, "if !r{r} {{ fail() }}").unwrap();
    }
    for e in &program.releases {
        if let Some(tag) = e.enabled {
            writeln!(code, "if r{tag} {{").unwrap();
        }
        writeln!(code, r#"println!("{}\t{{:?}}",r{});"#, e.receiver, e.reg).unwrap();
        if e.enabled.is_some() {
            code.push('}');
        }
    }
    code.push('}');
    code
}

pub fn build(program: &Program, policy: &Policy, output: &str) -> Result<()> {
    let path = Path::new(output);
    if path.exists() {
        return Err(format!("output already exists: {output}"));
    }
    let dir = path.with_file_name(format!(".raspel-build-{}", std::process::id()));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let temp = dir.join("program");
    let result = (|| -> Result<()> {
        let mut child = Command::new("rustc")
            .args(["--edition=2021", "--crate-name", "raspel_output", "-", "-o"])
            .arg(&temp)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let written = child
            .stdin
            .take()
            .unwrap()
            .write_all(generate(program, policy).as_bytes());
        let status = child.wait().map_err(|e| e.to_string())?;
        written.map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("native compilation failed".into());
        }
        fs::hard_link(&temp, path).map_err(|e| e.to_string())
    })();
    let _ = fs::remove_file(&temp);
    let _ = fs::remove_dir(&dir);
    result
}
