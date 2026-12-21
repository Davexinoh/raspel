//! Canonical bounded proof payload. The trusted host protects the snapshot
//! against replacement and rollback, just as with the symbolic runtime.
use super::{Cell, Domain, Group, Mask, Need, Policy, Result, Summary};
use crate::runtime::{invalid, Reader};
use std::{collections::BTreeSet, fmt::Write};

const MAX_BYTES: usize = 1 << 20;

fn mask(r: &mut Reader, within: &Mask) -> Result<Mask> {
    let m = Mask::read(r.line()?, within)?;
    if m.empty() {
        return Err(invalid());
    }
    Ok(m)
}

impl Summary {
    pub(super) fn encode(&self) -> Result<String> {
        let mut out = String::new();
        for groups in &self.0 {
            for group in groups {
                writeln!(out, "{}", group.permissions.len()).unwrap();
                for m in &group.permissions {
                    writeln!(out, "{m}").unwrap();
                }
                writeln!(out, "{}", group.cells.len()).unwrap();
                for (cell, count) in &group.cells {
                    writeln!(out, "{count}").unwrap();
                    writeln!(out, "{}\n{}", cell.states, cell.needs.len()).unwrap();
                    for need in &cell.needs {
                        writeln!(out, "{}\n{}", need.minimum, need.images.len()).unwrap();
                        for (m, n) in &need.images {
                            if *n == 1 {
                                writeln!(out, "{m}").unwrap();
                            } else {
                                writeln!(out, "{m}*{n}").unwrap();
                            }
                        }
                    }
                    if out.len() > MAX_BYTES {
                        return Err("bounded proof exceeds 1 MiB, no history discarded".into());
                    }
                }
            }
        }
        Ok(out)
    }

    pub(super) fn decode(data: &str, domain: &Domain, policy: &Policy) -> Result<Self> {
        if data.len() > MAX_BYTES {
            return Err(invalid());
        }
        let mut r = Reader(data);
        let all = domain.all();
        let cardinality = domain.cardinality();
        let mut summary = Self(Vec::new());
        for scope in &policy.scopes {
            let mut groups = Vec::new();
            for _ in domain.partition(&scope.known) {
                let mut permissions = Vec::new();
                let size = r.number()?;
                if size != domain.len() {
                    return Err(invalid());
                }
                for i in 0..size {
                    let m = Mask::read(r.line()?, &all)?;
                    if !m.empty() && !m.contains(i) {
                        return Err(invalid());
                    }
                    permissions.push(m);
                }
                for (i, a) in permissions.iter().enumerate() {
                    for (j, b) in permissions.iter().enumerate() {
                        if a.contains(j) != b.contains(i) {
                            return Err(invalid());
                        }
                    }
                }
                let mut endpoints = Mask::default();
                for row in &permissions {
                    endpoints.union(row);
                }
                let mut covered = Mask::default();
                let n = r.number()?;
                if n == 0 {
                    return Err(invalid());
                }
                let mut width = 0u128;
                let mut cells = Vec::new();
                for _ in 0..n {
                    let count: u128 = r.line()?.parse().map_err(|_| invalid())?;
                    width = width.checked_add(count).ok_or_else(invalid)?;
                    if count == 0 || width > 1u128.checked_shl(scope.budget).unwrap_or(u128::MAX) {
                        return Err(invalid());
                    }
                    let states = mask(&mut r, &endpoints)?;
                    covered.union(&states);
                    let mut cell = Cell {
                        states,
                        needs: BTreeSet::new(),
                    };
                    for _ in 0..r.number()? {
                        let minimum: u128 = r.line()?.parse().map_err(|_| invalid())?;
                        let size = r.number()?;
                        if minimum < 2 || size == 0 || size > domain.len() {
                            return Err(invalid());
                        }
                        let mut images = Vec::new();
                        let mut union = Mask::default();
                        let mut total = 0u128;
                        for _ in 0..size {
                            let line = r.line()?;
                            let (bits, weight) = line.split_once('*').unwrap_or((line, "1"));
                            let n: u128 = weight.parse().map_err(|_| invalid())?;
                            total = total.checked_add(n).ok_or_else(invalid)?;
                            let image = Mask::read(bits, &cell.states)?;
                            if image.empty() || n == 0 || total > cardinality {
                                return Err(invalid());
                            }
                            union.union(&image);
                            images.push((image, n));
                        }
                        if !images.is_sorted() || union != cell.states {
                            return Err(invalid());
                        }
                        // Keep old repeated masks in their original order until
                        // the next transformation normalizes their weights.
                        let need = Need { minimum, images };
                        if total < minimum || cell.needs.last().is_some_and(|p| p >= &need) {
                            return Err(invalid());
                        }
                        cell.needs.insert(need);
                    }
                    cells.push((cell, count));
                }
                if !cells.windows(2).all(|pair| pair[0].0 < pair[1].0) || covered != endpoints {
                    return Err(invalid());
                }
                groups.push(Group { permissions, cells });
            }
            summary.0.push(groups);
        }
        if !r.0.is_empty() {
            return Err(invalid());
        }
        Ok(summary)
    }
}
