//! Register promotion and copy propagation for the acyclic entry point.
//! Helpers use a different calling convention internally and are linked later.
use super::Code;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct Ins {
    op: u8,
    d: u8,
    s: u8,
    off: i16,
    k: i32,
}
impl Ins {
    fn reads(self) -> u16 {
        let d = 1 << self.d;
        let s = 1 << self.s;
        match self.op {
            0 | 0x05 | 0x18 | 0xb7 => 0,
            0x85 => 0b1111, // ratio_tail takes a zero accumulator in r0
            0x95 => 1,
            0xbf | 0x79 | 0x71 => s,
            0x7a => d,
            0x7b => d | s,
            op if op & 8 != 0 => d | s,
            _ => d,
        }
    }
    fn writes(self) -> u16 {
        match self.op {
            0x85 => 63,
            0 | 0x7b | 0x7a => 0,
            op if op & 7 == 5 => 0,
            _ => 1 << self.d,
        }
    }
    fn slot(self) -> Option<i16> {
        match self.op {
            0x79 if self.s == 10 => Some(self.off),
            0x7a | 0x7b if self.d == 10 => Some(self.off),
            _ => None,
        }
    }
}

// One slot denotes one lexical binding (or one expression spill depth).
// Disjoint live intervals may use the same register. Treat a call as a
// write to all caller-saved registers, even if its current body uses fewer.
fn promote(code: &mut [Ins], targets: &[usize]) {
    let mut occupied = liveness(code, targets);
    for (live, i) in occupied.iter_mut().zip(code.iter()) {
        *live |= i.writes();
    }
    let mut spans = BTreeMap::new();
    for (pc, i) in code.iter().enumerate() {
        if let Some(slot) = i.slot() {
            let span = spans.entry(slot).or_insert((pc, pc, 0usize));
            span.1 = pc;
            span.2 += 1;
        }
    }
    let mut spans = spans.into_iter().collect::<Vec<_>>();
    spans.sort_by_key(|(_, (_, _, n))| std::cmp::Reverse(*n));
    for (slot, (a, b, _)) in spans {
        let used = occupied[a..=b].iter().fold(0, |a, b| a | b);
        // Reserve the whole interval, including holes between uses. A
        // nested binding must never borrow its enclosing binding's slot.
        let Some(reg) = [7, 8, 5, 4, 0, 3, 2]
            .into_iter()
            .find(|r| used & (1 << r) == 0)
        else {
            continue;
        };
        for live in &mut occupied[a..=b] {
            *live |= 1 << reg;
        }
        for i in &mut code[a..=b] {
            if i.slot() != Some(slot) {
                continue;
            }
            match i.op {
                0x79 => {
                    i.op = 0xbf;
                    i.s = reg;
                }
                0x7b => {
                    i.op = 0xbf;
                    i.d = reg;
                }
                _ => {
                    i.op = 0xb7;
                    i.d = reg;
                }
            }
            i.off = 0;
        }
    }
}

#[derive(Clone, Default)]
struct State {
    regs: [usize; 11],
    mem: BTreeMap<(usize, i16), usize>,
    constants: BTreeMap<i32, usize>,
}
impl State {
    fn intersect(&mut self, other: &Self) {
        for (a, b) in self.regs.iter_mut().zip(other.regs) {
            if *a != b {
                *a = 0;
            }
        }
        self.mem.retain(|k, v| other.mem.get(k) == Some(v));
        self.constants
            .retain(|k, v| other.constants.get(k) == Some(v));
    }
}

// Compute forward must-alias sets. At merges only facts true on every
// incoming edge survive. A call invalidates its argument and result registers.
fn propagate(code: &mut [Ins], targets: &[usize]) {
    let mut at: BTreeMap<usize, State> = BTreeMap::new();
    let mut state = State::default();
    // Agave and Firedancer both initialize r0 to zero on program entry.
    // This does not apply at the entry of an internal function.
    state.constants.insert(0, usize::MAX);
    state.regs[0] = usize::MAX;
    let high = code.iter().map(|i| i.k).collect::<Vec<_>>();
    let mut wide = BTreeMap::new();
    let mut flow = true;
    for (pc, i) in code.iter_mut().enumerate() {
        if let Some(edge) = at.remove(&pc) {
            if flow {
                state.intersect(&edge);
            } else {
                state = edge;
            }
            flow = true;
        }
        if !flow {
            continue;
        }
        let State {
            regs,
            mem,
            constants,
        } = &mut state;
        let id = pc + 1;
        let d = usize::from(i.d);
        let s = usize::from(i.s);
        let same = |r: usize| -> u8 {
            if regs[r] != 0 {
                for a in [9, 8, 7, 5, 4, 3, 0, 1, 2] {
                    if regs[a] == regs[r] {
                        return a as u8;
                    }
                }
            }
            r as u8
        };
        if i.op & 7 == 5 && !matches!(i.op, 0x85 | 0x95 | 0x05) {
            i.d = same(d);
        }
        if i.op == 0x7b || (i.op & 8 != 0 && matches!(i.op & 7, 5 | 7)) {
            i.s = same(s);
        }
        match i.op {
            0x18 => {
                let val = *wide.entry((i.k, high[pc + 1])).or_insert(id);
                if regs[d] == val {
                    i.op = 0;
                } else if let Some(a) = regs.iter().position(|r| *r == val) {
                    i.op = 0xbf;
                    i.s = a as u8;
                    i.k = 0;
                }
                regs[d] = val;
            }
            0x79 if matches!(s, 6 | 10) => {
                let value = *mem.entry((s, i.off)).or_insert(id);
                if regs[d] == value {
                    i.op = 0;
                } else if let Some(a) = regs.iter().position(|r| *r == value) {
                    i.op = 0xbf;
                    i.s = a as u8;
                    i.off = 0;
                }
                regs[d] = value;
            }
            0x7b => {
                if regs[s] == 0 {
                    regs[s] = id;
                }
                mem.insert((d, i.off), regs[s]);
            }
            0x7a => {
                mem.insert((d, i.off), *constants.entry(i.k).or_insert(id));
            }
            0xb7 => {
                let val = *constants.entry(i.k).or_insert(id);
                if regs[d] == val {
                    i.op = 0;
                }
                regs[d] = val;
            }
            0xbf => {
                if regs[s] == 0 {
                    regs[s] = id;
                }
                if regs[d] == regs[s] {
                    i.op = 0;
                }
                regs[d] = regs[s];
            }
            0x85 => regs[..6].fill(0),
            _ if i.writes() != 0 => regs[d] = id,
            _ => {}
        }
        if targets[pc] != 0 {
            at.entry(targets[pc])
                .and_modify(|edge| edge.intersect(&state))
                .or_insert_with(|| state.clone());
        }
        flow = !matches!(i.op, 0x05 | 0x95);
    }
}

// Coalesce a copy into a register that dies at that copy. Stop at a
// control-flow join or a taken edge which needs the destination. No
// values may be live across a helper via caller-saved registers.
fn forward(
    code: &mut [Ins],
    pc: usize,
    live: &[u16],
    first: &[usize],
    targets: &[usize],
) -> Option<usize> {
    let Ins { d, s, .. } = code[pc];
    if d == s {
        code[pc].op = 0;
        return Some(pc + 1);
    }
    if live[pc + 1] & (1 << s) != 0 || s == 6 || s == 10 || d == 6 || d == 10 {
        return None;
    }
    let mut end = pc + 1;
    let mut reach = pc;
    // Include both sides of a diamond, even if one side overwrites d.
    // No predecessor outside this interval may enter the renamed region.
    while end < code.len() && (end <= reach || live[end] & (1 << d) != 0) {
        if first[end] <= pc {
            return None;
        }
        let ins = code[end];
        if reach <= end
            && ins.op == 0xbf
            && ins.d == s
            && ins.s == d
            && live[end + 1] & (1 << d) == 0
        {
            code[end].op = 0;
            break;
        }
        if matches!(ins.op, 0x95 | 0x85)
            || ins.writes() & (1 << s) != 0
            || ins.reads() & (1 << s) != 0
        {
            return None;
        }
        if targets[end] != 0 && live[targets[end]] & (1 << d) != 0 {
            reach = reach.max(targets[end]);
        }
        end += 1;
    }
    for ins in &mut code[pc + 1..end] {
        if ins.op == 0 {
            continue;
        }
        if ins.d == d && !matches!(ins.op, 0x05) {
            ins.d = s;
        }
        if ins.s == d
            && (matches!(ins.op, 0x79 | 0x7b | 0x71)
                || (ins.op & 8 != 0 && matches!(ins.op & 7, 5 | 7)))
        {
            ins.s = s;
        }
    }
    code[pc].op = 0;
    Some(end)
}

fn liveness(code: &[Ins], targets: &[usize]) -> Vec<u16> {
    let mut live = vec![0u16; code.len() + 1];
    for (pc, i) in code.iter().enumerate().rev() {
        let next = match i.op {
            0x95 => 0,
            0x05 => live[targets[pc]],
            op if op & 7 == 5 && op != 0x85 => live[pc + 1] | live[targets[pc]],
            _ => live[pc + 1],
        };
        live[pc] = i.reads() | (next & !i.writes());
    }
    live
}

pub(super) fn compact(c: &mut Code, call_regions: &[(usize, usize)]) {
    let mut code: Vec<Ins> = c
        .text
        .chunks_exact(8)
        .map(|b| Ins {
            op: b[0],
            d: b[1] & 15,
            s: b[1] >> 4,
            off: i16::from_le_bytes([b[2], b[3]]),
            k: i32::from_le_bytes(b[4..].try_into().unwrap()),
        })
        .collect();
    let mut labels = vec![false; code.len() + 1];
    let mut first = vec![usize::MAX; code.len() + 1];
    let mut targets = vec![0; code.len()];
    for (pc, target) in &c.fixups {
        if code[pc / 8].op != 0x85 {
            let at = c.labels[target] / 8;
            labels[at] = true;
            first[at] = first[at].min(pc / 8);
            targets[pc / 8] = at;
        }
    }
    promote(&mut code, &targets);
    propagate(&mut code, &targets);
    for _ in 0..4 {
        let live = liveness(&code, &targets);
        let mut changed = false;
        for pc in 0..code.len() {
            let i = code[pc];
            // Only discard pure instructions. All checks and their branch
            // destinations remain intact, even for unused results.
            if matches!(i.op, 0xbf | 0x79 | 0xb7 | 0x18) && live[pc + 1] & i.writes() == 0 {
                code[pc].op = 0;
                changed = true;
            } else if i.op == 0xbf && pc > 0 && !labels[pc] && live[pc + 1] & (1 << i.s) == 0 {
                let last = &mut code[pc - 1];
                if matches!(last.op, 0x79 | 0xbf | 0xb7) && last.d == i.s {
                    last.d = i.d;
                    code[pc].op = 0;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    for _ in 0..6 {
        let live = liveness(&code, &targets);
        let mut pc = 0;
        let mut changed = false;
        while pc < code.len() {
            if code[pc].op == 0xbf {
                if let Some(next) = forward(&mut code, pc, &live, &first, &targets) {
                    changed = true;
                    pc = next;
                    continue;
                }
            }
            pc += 1;
        }
        if !changed {
            break;
        }
    }
    // Non-calling leaves may exchange the pointer and first scratch
    // register. Only leaves with calls need the callee-saved base.
    let mut save = vec![false; code.len()];
    let mut usual = vec![false; code.len()];
    for &(lo, hi) in call_regions {
        save[lo] = true;
        usual[lo..hi].fill(true);
    }
    let swap = |r| match r {
        1 => 6,
        6 => 1,
        _ => r,
    };
    code[0].op = 0; // delayed mov r6,r1
    let mut offsets = Vec::with_capacity(code.len() + 1);
    c.text.clear();
    for (pc, i) in code.iter().enumerate() {
        offsets.push(c.text.len());
        if save[pc] {
            c.mov(6, 1);
        }
        if i.op != 0 || (pc > 0 && code[pc - 1].op == 0x18) {
            let (d, s) = if usual[pc] || i.op == 0 {
                (i.d, i.s)
            } else {
                (swap(i.d), swap(i.s))
            };
            c.emit(i.op, d, s, i.off, i.k);
        }
    }
    offsets.push(c.text.len());
    for (pc, _) in &mut c.fixups {
        *pc = offsets[*pc / 8] + usize::from(save[*pc / 8]) * 8;
    }
    for pc in c.labels.values_mut() {
        *pc = offsets[*pc / 8];
    }
}
