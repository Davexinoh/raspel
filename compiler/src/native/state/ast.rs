//! Checked U64 expressions over public instruction words and one owned account.
//! Bind names here so both evaluators consume the same resolved destinations.
use crate::{parser, Parser, Result, Token};

#[derive(Debug)]
pub(super) struct Contract {
    pub(super) inputs: Vec<String>,
    pub(super) fields: Vec<String>,
    pub(super) signer: bool,
    pub(super) locals: usize,
    pub(super) body: Vec<Stmt>,
}

#[derive(Debug)]
pub(super) enum Stmt {
    Set(Dest, Expr),
    Require(Cond),
    If(Cond, Vec<Stmt>, Vec<Stmt>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Dest {
    Field(usize),
    Local(usize),
}

#[derive(Debug)]
pub(super) struct Cond(pub(super) Expr, pub(super) String, pub(super) Expr);

#[derive(Debug, PartialEq)]
pub(super) enum Expr {
    Literal(u64),
    Input(usize),
    Read(Dest),
    Call(String, Vec<Expr>),
}

struct Scope {
    inputs: Vec<String>,
    fields: Vec<String>,
    // Only initialized and in-scope bindings appear here. Slots are unique.
    bindings: Vec<(String, usize, bool)>,
    locals: usize,
}

fn name(p: &mut Parser) -> Result<Token> {
    let t = p.name()?;
    if matches!(
        t.text.as_str(),
        "public"
            | "account"
            | "out"
            | "mut"
            | "owned"
            | "signer"
            | "require"
            | "var"
            | "U64"
            | "muldiv"
            | "muldiv_up"
            | "muldiv_strict"
            | "pow_scaled"
    ) {
        return Err(t.error("reserved state identifier"));
    }
    Ok(t)
}

fn declaration(p: &mut Parser, names: &mut Vec<String>) -> Result<()> {
    let t = name(p)?;
    if names.contains(&t.text) {
        return Err(t.error("duplicate declaration"));
    }
    p.expect(":")?;
    p.expect("U64")?;
    p.expect(";")?;
    names.push(t.text);
    Ok(())
}

pub(super) fn parse(source: &str) -> Result<Contract> {
    let mut p = parser(source)?;
    let mut scope = Scope {
        inputs: vec![],
        fields: vec![],
        bindings: vec![],
        locals: 0,
    };
    loop {
        p.expect("public")?;
        if p.peek() == "account" {
            break;
        }
        p.expect("input")?;
        if scope.inputs.len() == 128 {
            return Err(p.take().error("at most 128 public inputs"));
        }
        declaration(&mut p, &mut scope.inputs)?;
    }
    for word in ["account", "out", "mut", "owned"] {
        p.expect(word)?;
    }
    let signer = p.peek() == "signer";
    if signer {
        p.take();
    }
    p.expect("{")?;
    while p.peek() != "}" {
        if scope.fields.len() == 1024 {
            return Err(p.take().error("at most 1024 account fields"));
        }
        declaration(&mut p, &mut scope.fields)?;
    }
    p.expect("}")?;
    if scope.fields.is_empty() {
        return Err("expected at least one public account field".into());
    }
    let body = scope.statements(&mut p, "<end>", 0)?;
    if body.is_empty() {
        return Err("expected a state transition".into());
    }
    Ok(Contract {
        inputs: scope.inputs,
        fields: scope.fields,
        signer,
        locals: scope.locals,
        body,
    })
}

impl Scope {
    fn destination(&self, p: &mut Parser, t: &Token, write: bool) -> Result<Dest> {
        if t.text == "out" {
            p.expect(".")?;
            let field = name(p)?;
            return self
                .fields
                .iter()
                .position(|s| s == &field.text)
                .map(Dest::Field)
                .ok_or_else(|| field.error("unknown account field"));
        }
        let Some((_, slot, mutable)) = self.bindings.iter().find(|b| b.0 == t.text) else {
            return Err(t.error("expected a declared local or out.field"));
        };
        if write && !mutable {
            return Err(t.error("cannot assign to an immutable local"));
        }
        Ok(Dest::Local(*slot))
    }

    fn expr(&self, p: &mut Parser) -> Result<Expr> {
        // Bounding tokens also bounds left-deep trees built without parentheses.
        let limit = p.pos + 128;
        let value = self.binary(p, 0, limit)?;
        if p.pos > limit {
            return Err(p.tokens[limit].error("state expression too long"));
        }
        Ok(value)
    }

    fn binary(&self, p: &mut Parser, min_prec: u8, limit: usize) -> Result<Expr> {
        let t = p.take();
        if p.pos > limit {
            return Err(t.error("state expression too long"));
        }
        let mut left = match t.text.as_str() {
            "(" => {
                let inner = self.binary(p, 0, limit)?;
                p.expect(")")?;
                inner
            }
            "muldiv" | "muldiv_up" | "muldiv_strict" | "pow_scaled" => {
                p.expect("(")?;
                let mut args = vec![self.binary(p, 0, limit)?];
                let arity = if t.text == "pow_scaled" { 2 } else { 3 };
                while args.len() < arity {
                    p.expect(",")?;
                    args.push(self.binary(p, 0, limit)?);
                }
                p.expect(")")?;
                Expr::Call(t.text, args)
            }
            n if n.as_bytes()[0].is_ascii_digit() => {
                Expr::Literal(n.parse().map_err(|_| t.error("expected a U64 literal"))?)
            }
            n => match self.inputs.iter().position(|s| s == n) {
                Some(id) => Expr::Input(id),
                None => Expr::Read(self.destination(p, &t, false)?),
            },
        };
        loop {
            let prec = match p.peek() {
                "+" | "-" => 1,
                "*" | "/" | "%" => 2,
                _ => break,
            };
            if prec < min_prec {
                break;
            }
            let op = p.take();
            let right = self.binary(p, prec + 1, limit)?;
            left = Expr::Call(op.text, vec![left, right]);
        }
        Ok(left)
    }

    fn condition(&self, p: &mut Parser) -> Result<Cond> {
        let left = self.expr(p)?;
        let cmp = p.take();
        if !matches!(cmp.text.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") {
            return Err(cmp.error("expected a comparison"));
        }
        Ok(Cond(left, cmp.text, self.expr(p)?))
    }

    fn branch(&mut self, p: &mut Parser, depth: usize) -> Result<Stmt> {
        if depth >= 32 {
            return Err(p.take().error("too many nested state branches"));
        }
        p.expect("if")?;
        let test = self.condition(p)?;
        p.expect("{")?;
        let yes = self.statements(p, "}", depth + 1)?;
        let no = if p.peek() == "else" {
            p.take();
            if p.peek() == "if" {
                vec![self.branch(p, depth + 1)?]
            } else {
                p.expect("{")?;
                self.statements(p, "}", depth + 1)?
            }
        } else {
            vec![]
        };
        Ok(Stmt::If(test, yes, no))
    }

    fn statements(&mut self, p: &mut Parser, end: &str, depth: usize) -> Result<Vec<Stmt>> {
        let mark = self.bindings.len();
        let mut body = vec![];
        while p.peek() != end {
            if p.peek() == "if" {
                body.push(self.branch(p, depth)?);
                continue;
            }
            let t = p.take();
            let stmt = match t.text.as_str() {
                "require" => Stmt::Require(self.condition(p)?),
                "let" | "var" => {
                    let id = name(p)?;
                    if self.inputs.contains(&id.text)
                        || self.bindings.iter().any(|b| b.0 == id.text)
                    {
                        return Err(id.error("duplicate binding"));
                    }
                    p.expect("=")?;
                    let value = self.expr(p)?;
                    if self.locals == 512 {
                        return Err(id.error("at most 512 state locals"));
                    }
                    let slot = self.locals;
                    self.locals += 1;
                    self.bindings.push((id.text, slot, t.text == "var"));
                    Stmt::Set(Dest::Local(slot), value)
                }
                _ => {
                    let dest = self.destination(p, &t, true)?;
                    p.expect("=")?;
                    Stmt::Set(dest, self.expr(p)?)
                }
            };
            p.expect(";")?;
            body.push(stmt);
        }
        p.expect(end)?;
        self.bindings.truncate(mark);
        Ok(body)
    }
}

const SCALE: u64 = 1_000_000_000_000_000_000;

fn arithmetic(op: &str, args: &[u64]) -> Option<u64> {
    match (op, args) {
        ("+", &[a, b]) => a.checked_add(b),
        ("-", &[a, b]) => a.checked_sub(b),
        ("*", &[a, b]) => a.checked_mul(b),
        ("/", &[a, b]) => a.checked_div(b),
        ("%", &[a, b]) => a.checked_rem(b),
        ("muldiv" | "muldiv_up" | "muldiv_strict", &[a, b, d]) if d != 0 => {
            let product = u128::from(a) * u128::from(b);
            let den = u128::from(d);
            let value = match op {
                "muldiv_up" => product.div_ceil(den),
                "muldiv_strict" => product.checked_sub(1)? / den,
                _ => product / den,
            };
            value.try_into().ok()
        }
        ("pow_scaled", &[mut x, mut n]) if x <= SCALE && n <= 65535 => {
            // Every operand stays <= SCALE. Truncate after each multiplication.
            let mul = |a, b| ((a as u128 * b as u128) / SCALE as u128) as u64;
            let mut value = SCALE;
            while n > 0 {
                if n & 1 != 0 {
                    value = mul(value, x);
                }
                n >>= 1;
                if n != 0 {
                    x = mul(x, x);
                }
            }
            Some(value)
        }
        _ => None,
    }
}

struct Frame<'a> {
    inputs: &'a [u64],
    fields: Vec<u64>,
    locals: Vec<u64>,
}

impl Frame<'_> {
    fn value(&self, expr: &Expr) -> Result<u64> {
        match expr {
            Expr::Literal(n) => Ok(*n),
            Expr::Input(i) => Ok(self.inputs[*i]),
            Expr::Read(Dest::Field(i)) => Ok(self.fields[*i]),
            Expr::Read(Dest::Local(i)) => Ok(self.locals[*i]),
            Expr::Call(op, args) => {
                let mut values = [0; 3];
                for (slot, arg) in values.iter_mut().zip(args) {
                    *slot = self.value(arg)?;
                }
                arithmetic(op, &values[..args.len()]).ok_or_else(|| format!("checked {op} failed"))
            }
        }
    }
    fn test(&self, Cond(lhs, op, rhs): &Cond) -> Result<bool> {
        let a = self.value(lhs)?;
        let b = self.value(rhs)?;
        Ok(match op.as_str() {
            "==" => a == b,
            "!=" => a != b,
            "<" => a < b,
            "<=" => a <= b,
            ">" => a > b,
            ">=" => a >= b,
            _ => return Err("invalid comparison".into()),
        })
    }
    fn run(&mut self, statements: &[Stmt]) -> Result<()> {
        for stmt in statements {
            match stmt {
                Stmt::Set(dest, expr) => {
                    let value = self.value(expr)?;
                    match dest {
                        Dest::Field(i) => self.fields[*i] = value,
                        Dest::Local(i) => self.locals[*i] = value,
                    }
                }
                Stmt::Require(cond) => {
                    if !self.test(cond)? {
                        return Err("require failed".into());
                    }
                }
                Stmt::If(cond, yes, no) => self.run(if self.test(cond)? { yes } else { no })?,
            }
        }
        Ok(())
    }
}

pub(super) fn evaluate(contract: &Contract, inputs: &[u64], fields: &[u64]) -> Result<Vec<u64>> {
    if inputs.len() != contract.inputs.len() || fields.len() != contract.fields.len() {
        return Err("state word count mismatch".into());
    }
    // Keep prior account data intact on every error path.
    let mut frame = Frame {
        inputs,
        fields: fields.to_vec(),
        locals: vec![0; contract.locals],
    };
    frame.run(&contract.body)?;
    Ok(frame.fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "public input x: U64; public account out mut owned { n: U64; }";

    #[test]
    fn signer_is_explicit_and_only_follows_owned() {
        let program = format!("{HEADER} out.n = x;");
        assert!(!parse(&program).unwrap().signer);
        assert!(
            parse(&program.replace("owned", "owned signer"))
                .unwrap()
                .signer
        );
        for bad in ["signer owned", "signer", "owned signer signer"] {
            assert!(parse(&program.replace("owned", bad)).is_err());
        }
    }

    #[test]
    fn state_requires_explicit_public_words_and_lexical_bindings() {
        for body in [
            "x = 5;",
            "var a; out.n = a;",
            "var a = a;",
            "let a = x; a = 1;",
            "var x = 1;",
            "if x == 1 { var y = x; } out.n = y;",
            "if x == 1 { var y = x; } else { y = 2; }",
            "out.unknown = 1;",
            "out.n = muldiv(1, 2);",
            "out.n = unknown(1, 2);",
            "out.n = 18446744073709551616;",
            "out.n = 1; }",
        ] {
            assert!(parse(&format!("{HEADER} {body}")).is_err(), "{body}");
        }
        for header in [
            HEADER.replace("public input", "input"),
            HEADER.replace("public account", "account"),
            HEADER.replace("mut owned", "mut"),
            HEADER.replace("U64", "Int"),
            HEADER.replace("n: U64;", "n: U64; n: U64;"),
        ] {
            assert!(parse(&format!("{header} out.n = x;")).is_err());
        }
    }

    #[test]
    fn nested_syntax_and_long_left_spines_are_bounded() {
        for body in [
            format!("out.n = {}1{};", "(".repeat(2048), ")".repeat(2048)),
            format!("out.n = {}1;", "1+".repeat(2048)),
            format!("{}{}", "if x == 0 {".repeat(2048), "}".repeat(2048)),
            format!("{}{{}}", "if x == 0 {} else ".repeat(2048)),
        ] {
            assert!(parse(&format!("{HEADER} {body}")).is_err());
        }
    }

    #[test]
    fn scoped_execution_reads_prior_state_and_checks_late_errors() {
        let c = parse(&format!(
            "{HEADER}
            var a = out.n;
            if x > 0 {{ let k = 4; a = a + k * x; }} else {{ let k = 3; a = a - k; }}
            out.n = a - 3 - 1;
            require out.n <= 15;"
        ))
        .unwrap();
        assert_eq!(evaluate(&c, &[2], &[10]).unwrap(), [14]);
        assert_eq!(evaluate(&c, &[0], &[10]).unwrap(), [3]);
        assert!(evaluate(&c, &[3], &[10]).is_err());
        assert!(evaluate(&c, &[0], &[2]).is_err());
        assert!(evaluate(&c, &[u64::MAX], &[10]).is_err());
        assert!(evaluate(&c, &[], &[10]).is_err());
    }

    #[test]
    fn strict_ratio_subtracts_before_narrowing_and_power_rounds_each_step() {
        let m = u64::MAX;
        assert_eq!(arithmetic("muldiv", &[m, m, m]), Some(m));
        assert_eq!(arithmetic("muldiv_up", &[m, m, m]), Some(m));
        assert_eq!(arithmetic("muldiv_strict", &[1 << 63, 2, 1]), Some(m));
        assert_eq!(arithmetic("muldiv_strict", &[0, 1, 1]), None);
        assert_eq!(arithmetic("muldiv_up", &[5, 3, 2]), Some(8));
        for op in ["muldiv", "muldiv_strict", "muldiv_up"] {
            assert_eq!(arithmetic(op, &[m, m, m - 1]), None);
            assert_eq!(arithmetic(op, &[1, 1, 0]), None);
        }
        assert_eq!(arithmetic("pow_scaled", &[0, 0]), Some(SCALE));
        assert_eq!(arithmetic("pow_scaled", &[SCALE, 65535]), Some(SCALE));
        assert_eq!(arithmetic("pow_scaled", &[SCALE / 2, 3]), Some(SCALE / 8));
        assert_eq!(arithmetic("pow_scaled", &[SCALE + 1, 0]), None);
        assert_eq!(arithmetic("pow_scaled", &[0, 65536]), None);
    }
}
