//! Finite-state sufficient statistic for deterministic releases and a
//! time-homogeneous, total, possibly nondeterministic transition relation.
mod domain;
mod snapshot;
use super::transition;
use crate::{
    policy::{self, Policy, Scope},
    Program, Result,
};
use domain::Domain;
use std::collections::BTreeSet;

type Mask = u64;

// One mask per *distinct value* of a historical target. Masks may coincide
// after paths merge. Preserve multiplicity inside a requirement, but share
// identical requirements across times, targets and policy lines.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Need {
    minimum: usize,
    images: Vec<Mask>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Cell {
    states: Mask,
    needs: BTreeSet<Need>,
}

struct Group {
    // Row i contains the possible companions of endpoint i for two
    // paths with equal permissions at every epoch. This relation need
    // not be transitive. Never take its equivalence closure.
    permissions: Vec<Mask>,
    // Merge equal future obligations, retaining exact transcript counts.
    cells: Vec<(Cell, u128)>,
}

struct Summary(Vec<Vec<Group>>);

fn split(set: Mask, classes: &[Mask]) -> impl Iterator<Item = Mask> + '_ {
    classes
        .iter()
        .map(move |part| part & set)
        .filter(|&m| m != 0)
}

fn post(mut set: Mask, edges: &[Mask]) -> Mask {
    let mut image = 0;
    while set != 0 {
        image |= edges[set.trailing_zeros() as usize];
        set &= set - 1;
    }
    image
}

impl Cell {
    fn require(&mut self, minimum: usize, mut images: Vec<Mask>) -> bool {
        if images.len() < minimum {
            return false;
        }
        // These values are possible at every endpoint in this cell.
        // Any future continuation from one endpoint preserves all of them.
        if minimum <= 1 || images.iter().filter(|&&m| m == self.states).count() >= minimum {
            return true;
        }
        images.sort_unstable();
        self.needs.insert(Need { minimum, images });
        true
    }

    fn map(&self, f: impl Fn(Mask) -> Mask) -> Option<Self> {
        let mut next = Self {
            states: f(self.states),
            needs: BTreeSet::new(),
        };
        for need in &self.needs {
            let images = need
                .images
                .iter()
                .copied()
                .map(&f)
                .filter(|&m| m != 0)
                .collect();
            if !next.require(need.minimum, images) {
                return None;
            }
        }
        Some(next)
    }
}

fn rows(all: Mask, classes: &[Mask]) -> Vec<Mask> {
    (0..all.count_ones())
        .map(|i| {
            classes
                .iter()
                .copied()
                .find(|m| m & (1u64 << i) != 0)
                .unwrap_or(0)
        })
        .collect()
}

impl Group {
    fn compact(&mut self) {
        self.cells.sort_unstable();
        self.cells.dedup_by(|later, earlier| {
            if earlier.0 != later.0 {
                return false;
            }
            // Total width was checked before merging. A silent update
            // cannot increase it.
            earlier.1 += later.1;
            true
        });
    }

    // Create the new epoch's support requirements. For preservation the
    // reference is the whole baseline, including all other transcripts.
    fn targets(&mut self, domain: &Domain, scope: &Scope) -> bool {
        let base = self.cells.iter().fold(0, |set, (c, _)| set | c.states);
        let rules = scope.protected.iter().map(|&(r, _)| (r, None)).chain(
            scope
                .minimums
                .iter()
                .map(|m| (m.target, Some(m.count as usize))),
        );
        for (target, floor) in rules {
            let labels = domain.partition(&[target]);
            let k = floor.unwrap_or_else(|| split(base, &labels).count());
            for (cell, _) in &mut self.cells {
                if !cell.require(k, split(cell.states, &labels).collect()) {
                    return false;
                }
            }
        }
        true
    }

    fn advance(&mut self, edges: &[Mask], allowed: &[Mask]) {
        // R^T A R over the Boolean semiring, then require equal
        // permissions on the new row. At most n^2 bits per group.
        let mut next = vec![0; edges.len()];
        for (&a, &neighbors) in edges.iter().zip(&self.permissions) {
            let possible = post(neighbors, edges);
            for (j, row) in next.iter_mut().enumerate() {
                if a & (1u64 << j) != 0 {
                    *row |= possible;
                }
            }
        }
        for (row, &permitted) in next.iter_mut().zip(allowed) {
            *row &= permitted;
        }
        self.permissions = next;
        for (cell, _) in &mut self.cells {
            // Totality keeps every nonempty image nonempty.
            *cell = cell
                .map(|m| post(m, edges))
                .expect("total image preserves prior support");
        }
    }

    fn release(
        &mut self,
        scope: &Scope,
        answers: &[Mask],
        requests: &[(Vec<Mask>, Vec<Mask>)],
    ) -> Result<bool> {
        if self
            .permissions
            .iter()
            .any(|&p| split(p, answers).nth(1).is_some())
        {
            return Ok(false);
        }
        let mut next = Vec::new();
        let mut width = 0u128;
        for (cell, count) in &self.cells {
            for (prefix, tag) in requests {
                if split(cell.states, prefix).any(|part| split(part, tag).nth(1).is_some()) {
                    return Ok(false);
                }
            }
            for part in split(cell.states, answers) {
                let Some(child) = cell.map(|m| m & part) else {
                    return Ok(false);
                };
                width = width
                    .checked_add(*count)
                    .ok_or("bounded transcript count exceeds u128")?;
                next.push((child, *count));
                if width > 1u128.checked_shl(scope.budget).unwrap_or(u128::MAX) {
                    return Ok(false);
                }
            }
        }
        self.cells = next;
        self.compact();
        Ok(true)
    }
}

pub(super) fn init(rules: &str, edge: &str) -> Result<Option<String>> {
    let (graph, policy) = policy::parse(rules)?;
    let domain = Domain::new(&graph, &policy)?;
    let (pair, contract) = transition::pair(rules, edge)?;
    domain.successors(&pair, &contract)?;
    let mut summary = Summary(vec![]);
    for scope in &policy.scopes {
        let mut groups = vec![];
        let allowed = domain.partition(&scope.allowed);
        for states in domain.partition(&scope.known) {
            let mut group = Group {
                permissions: rows(domain.all(), &split(states, &allowed).collect::<Vec<_>>()),
                cells: vec![(
                    Cell {
                        states,
                        needs: BTreeSet::new(),
                    },
                    1,
                )],
            };
            if !group.targets(&domain, scope) {
                return Ok(None);
            }
            groups.push(group);
        }
        summary.0.push(groups);
    }
    summary.encode().map(Some)
}

pub(super) fn advance(
    saved: &str,
    rules: &str,
    pair: &Program,
    contract: &Policy,
) -> Result<Option<String>> {
    let (graph, policy) = policy::parse(rules)?;
    let domain = Domain::new(&graph, &policy)?;
    let edges = domain.successors(pair, contract)?;
    let mut summary = Summary::decode(saved, &domain, &policy)?;
    for (groups, scope) in summary.0.iter_mut().zip(&policy.scopes) {
        let allowed = rows(domain.all(), &domain.partition(&scope.allowed));
        for group in groups {
            group.advance(&edges, &allowed);
            if !group.targets(&domain, scope) {
                return Ok(None);
            }
            group.compact();
        }
    }
    summary.encode().map(Some)
}

pub(super) fn release(saved: &str, graph: &Program, policy: &Policy) -> Result<Option<String>> {
    let domain = Domain::new(graph, policy)?;
    let mut summary = Summary::decode(saved, &domain, policy)?;
    for (groups, scope) in summary.0.iter_mut().zip(&policy.scopes) {
        if scope.trace.is_empty() {
            continue;
        }
        let answers = domain.partition(&scope.trace);
        // The individual requester can use its old view and only the
        // strict prefix of this operation, never the current tag itself.
        let requests: Vec<_> = scope
            .gates
            .iter()
            .filter(|g| g.request && scope.individual())
            .map(|g| {
                (
                    domain.partition(&scope.trace[..g.prefix]),
                    domain.partition(&scope.trace[g.prefix..=g.prefix]),
                )
            })
            .collect();
        for group in groups {
            if !group.release(scope, &answers, &requests)? {
                return Ok(None);
            }
        }
    }
    summary.encode().map(Some)
}

// Standalone checker. The snapshot contains neither messages, IDs nor a
// release log. The caller holds the stable session lock throughout a step.
pub(crate) const MAGIC: &str = "raspel-session-v2-bounded1";
pub(crate) struct Session {
    rules: String,
    edge: String,
    summary: String,
}

impl Session {
    pub(crate) fn new(rules: String, edge: String) -> Result<Option<Self>> {
        Ok(init(&rules, &edge)?.map(|summary| Self {
            rules,
            edge,
            summary,
        }))
    }

    pub(crate) fn decode(data: &str) -> Result<Self> {
        let mut r = super::Reader(data);
        if r.line()? != MAGIC {
            return Err(super::invalid());
        }
        let state = Self {
            rules: r.text()?,
            edge: r.text()?,
            summary: r.text()?,
        };
        if !r.0.is_empty() {
            return Err(super::invalid());
        }
        Ok(state)
    }

    pub(crate) fn save(&self, dir: &std::path::Path, file: &str) -> Result<()> {
        use std::io::Write;
        crate::storage::replace(dir, file, |out| {
            writeln!(out, "{MAGIC}")?;
            for s in [&self.rules, &self.edge, &self.summary] {
                super::frame(out, s)?;
            }
            Ok(())
        })
        .map_err(|e| format!("cannot commit bounded session: {e}"))
    }

    pub(crate) fn report(&self) -> Result<()> {
        let (graph, policy) = policy::parse(&self.rules)?;
        let domain = Domain::new(&graph, &policy)?;
        let summary = Summary::decode(&self.summary, &domain, &policy)?;
        let groups = summary.0.iter().flatten();
        let cells: usize = groups.clone().map(|g| g.cells.len()).sum();
        let width = groups
            .clone()
            .map(|g| g.cells.iter().map(|(_, n)| n).sum::<u128>())
            .max()
            .unwrap_or(0);
        let obligations: usize = groups
            .flat_map(|g| &g.cells)
            .map(|(c, _)| c.needs.len())
            .sum();
        println!(
            "BOUNDED | states={} representatives={cells} max_transcripts={width} obligations={obligations} proof_bytes={}",
            domain.all().count_ones(),
            self.summary.len()
        );
        Ok(())
    }

    pub(crate) fn step(&mut self, program: Option<&str>) -> Result<bool> {
        let proposal = if let Some(source) = program {
            let (mut graph, mut policy) = policy::parse(&self.rules)?;
            policy.link(&mut graph, crate::parser(source)?.program()?)?;
            release(&self.summary, &graph, &policy)?
        } else {
            let (pair, contract) = transition::pair(&self.rules, &self.edge)?;
            advance(&self.summary, &self.rules, &pair, &contract)?
        };
        let Some(next) = proposal else {
            return Ok(false);
        };
        self.summary = next;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: &str = "input x: Bool; input y: Bool; observer app budget 1;
        allow app x; preserve app y; retain app 2 values of y;";
    const FIRST: &str = "input x: Bool; reveal x to app;";

    #[test]
    fn repeated_noisy_state_reaches_a_fixed_size_proof() -> Result<()> {
        let mut session = Session::new(RULES.into(), "assume prev_x != next_x;".into())?.unwrap();
        assert!(session.step(Some(FIRST))?);
        let initial = session.summary.clone();
        for _ in 0..1000 {
            assert!(session.step(None)?);
            assert!(session.step(Some(FIRST))?);
            assert_eq!(session.summary, initial);
        }
        Ok(())
    }

    #[test]
    fn merging_endpoints_keeps_the_lifetime_width() -> Result<()> {
        let rules = RULES.replace("budget 1;", "budget 100;");
        let mut session = Session::new(rules, "assume true;".into())?.unwrap();
        for _ in 0..100 {
            assert!(session.step(Some(FIRST))?);
            assert!(session.step(None)?);
        }
        let (graph, policy) = policy::parse(&session.rules)?;
        let domain = Domain::new(&graph, &policy)?;
        let summary = Summary::decode(&session.summary, &domain, &policy)?;
        let cells = &summary.0[0][0].cells;
        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].1, 1u128 << 100);
        let saved = session.summary.clone();
        assert!(!session.step(Some(FIRST))?);
        assert_eq!(session.summary, saved);
        Ok(())
    }

    #[test]
    fn decoding_rejects_truncation_and_trailing_data() -> Result<()> {
        let saved = init(RULES, "assume true;")?.unwrap();
        let (graph, policy) = policy::parse(RULES)?;
        let domain = Domain::new(&graph, &policy)?;
        for n in 0..saved.len() {
            assert!(Summary::decode(&saved[..n], &domain, &policy).is_err());
        }
        assert_eq!(Summary::decode(&saved, &domain, &policy)?.encode()?, saved);
        assert!(Summary::decode(&(saved + "0\n"), &domain, &policy).is_err());
        Ok(())
    }

    #[test]
    fn equal_images_still_count_as_distinct_labels() {
        let mut cell = Cell {
            states: 0b11,
            needs: BTreeSet::new(),
        };
        assert!(cell.require(2, vec![1, 1, 2, 2]));
        let left = cell.map(|m| m & 1).unwrap();
        assert!(left.needs.is_empty());
        assert!(cell.require(3, vec![1, 1, 2, 2]));
        assert!(cell.map(|m| m & 1).is_none());
    }
}
