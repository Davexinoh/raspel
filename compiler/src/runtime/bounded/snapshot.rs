//! Canonical bounded proof payload. The trusted host protects the snapshot
//! against replacement and rollback, just as with the symbolic runtime.
use super::{Cell, Domain, Group, Mask, Need, Policy, Result, Summary};
use crate::runtime::{invalid, Reader};
use std::{collections::BTreeSet, fmt::Write};

const MAX_BYTES: usize = 1 << 20;

fn mask(r: &mut Reader, within: Mask) -> Result<Mask> {
    let m: Mask = r.line()?.parse().map_err(|_| invalid())?;
    if m == 0 || m & !within != 0 {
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
                        for m in &need.images {
                            writeln!(out, "{m}").unwrap();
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
        let mut summary = Self(Vec::new());
        for scope in &policy.scopes {
            let mut groups = Vec::new();
            for _ in domain.partition(&scope.known) {
                let mut permissions = Vec::new();
                let size = r.number()?;
                if size != domain.all().count_ones() as usize {
                    return Err(invalid());
                }
                for i in 0..size {
                    let m: Mask = r.line()?.parse().map_err(|_| invalid())?;
                    if m & !domain.all() != 0 || (m != 0 && m & (1u64 << i) == 0) {
                        return Err(invalid());
                    }
                    permissions.push(m);
                }
                for (i, &a) in permissions.iter().enumerate() {
                    for (j, &b) in permissions.iter().enumerate() {
                        if (a >> j) & 1 != (b >> i) & 1 {
                            return Err(invalid());
                        }
                    }
                }
                let endpoints = permissions.iter().fold(0, |a, b| a | b);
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
                    let states = mask(&mut r, endpoints)?;
                    let mut needs = BTreeSet::new();
                    for _ in 0..r.number()? {
                        let minimum = r.number()?;
                        let size = r.number()?;
                        if minimum < 2 || size < minimum || size > 64 {
                            return Err(invalid());
                        }
                        let mut images = Vec::new();
                        for _ in 0..size {
                            images.push(mask(&mut r, states)?);
                        }
                        if !images.is_sorted()
                            || images.iter().fold(0, |a, b| a | b) != states
                            || !needs.insert(Need { minimum, images })
                        {
                            return Err(invalid());
                        }
                    }
                    cells.push((Cell { states, needs }, count));
                }
                if !cells.windows(2).all(|pair| pair[0].0 < pair[1].0)
                    || cells.iter().fold(0, |m, (c, _)| m | c.states) != endpoints
                {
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
