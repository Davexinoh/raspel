//! Factor nested choices between the same two values. The schedule stays
//! intact. Only single-use intermediate words can become private i1 flags.
use crate::Program;
use std::collections::HashMap;
use std::fmt::Write;

struct Join {
    child: usize,
    invert: bool,
    op: &'static str,
}

struct Choice {
    words: [usize; 2],
    join: Option<Join>,
    flag_only: bool,
}

#[derive(Default)]
pub(super) struct Choices(HashMap<usize, Choice>);

impl Choices {
    // The caller visits scheduled definitions in SSA order. Each step
    // inspects at most two immediate children, even for a long chain.
    pub(super) fn record(&mut self, program: &Program, numbers: &[usize], uses: &[u8], id: usize) {
        let inst = &program.code[id];
        if inst.op != "select" {
            return;
        }
        // Treat equal arms as the same leaf, even at the bottom of
        // a chain. The original definition stays available to its users.
        let word = |arg: usize| {
            let r = numbers[arg];
            match self.0.get(&r) {
                Some(c) if c.words[0] == c.words[1] => c.words[0],
                _ => r,
            }
        };
        let arms = [word(inst.args[1]), word(inst.args[2])];
        let mut choice = Choice {
            words: arms,
            join: None,
            flag_only: false,
        };
        for (child, leaf, hit_on_true) in [(arms[0], arms[1], false), (arms[1], arms[0], true)] {
            if uses[child] != 1 {
                continue;
            }
            let Some(inner) = self.0.get_mut(&child) else {
                continue;
            };
            if !inner.words.contains(&leaf) {
                continue;
            }
            // The child flag selects its first word. A hit choosing
            // that word gives hit OR child. Otherwise use miss AND child.
            let first = inner.words[0] == leaf;
            inner.flag_only = true;
            choice.words = inner.words;
            choice.join = Some(Join {
                child,
                invert: first != hit_on_true,
                op: if first { "or" } else { "and" },
            });
            break;
        }
        self.0.insert(id, choice);
    }

    pub(super) fn emit(&self, ir: &mut String, id: usize, guard: usize) {
        let choice = &self.0[&id];
        if let Some(Join { child, invert, op }) = choice.join {
            let pred = if invert { "eq" } else { "ne" };
            writeln!(
                ir,
                "  %gate{id} = icmp {pred} i64 %r{guard}, 0
  %test{id} = {op} i1 %gate{id}, %test{child}"
            )
            .unwrap();
        } else {
            writeln!(ir, "  %test{id} = icmp ne i64 %r{guard}, 0").unwrap();
        }
        if !choice.flag_only {
            let [a, b] = choice.words;
            writeln!(ir, "  %r{id} = select i1 %test{id}, i64 %r{a}, i64 %r{b}").unwrap();
        }
    }
}
