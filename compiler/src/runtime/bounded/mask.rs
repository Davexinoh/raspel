// Little-endian words. Omit trailing zero words so equality and ordering
// are canonical, and old single-word snapshots keep their wire format.
use crate::{runtime::invalid, Result};
use std::fmt;

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Mask(Vec<u64>);

impl Mask {
    pub fn insert(&mut self, i: usize) {
        if self.0.len() <= i / 64 {
            self.0.resize(i / 64 + 1, 0);
        }
        self.0[i / 64] |= 1 << (i % 64);
    }
    pub fn contains(&self, i: usize) -> bool {
        self.0.get(i / 64).is_some_and(|x| x & (1 << (i % 64)) != 0)
    }
    pub fn members(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().enumerate().flat_map(|(i, &word)| {
            let mut bits = word;
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let bit = bits.trailing_zeros();
                bits &= bits - 1;
                Some(i * 64 + bit as usize)
            })
        })
    }
    pub fn union(&mut self, other: &Self) {
        self.0.resize(self.0.len().max(other.0.len()), 0);
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a |= b;
        }
    }
    pub fn intersect(&self, other: &Self) -> Self {
        let mut words: Vec<_> = self.0.iter().zip(&other.0).map(|(a, b)| a & b).collect();
        while words.last() == Some(&0) {
            words.pop();
        }
        Self(words)
    }
    pub fn empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn read(raw: &str, within: &Self) -> Result<Self> {
        if raw == "0" {
            return Ok(Self::default());
        }
        let mut words = Vec::new();
        for part in raw.split(':') {
            if words.len() >= within.0.len() {
                return Err(invalid());
            }
            let word: u64 = part.parse().map_err(|_| invalid())?;
            if word & !within.0[words.len()] != 0 {
                return Err(invalid());
            }
            words.push(word);
        }
        if words.last() == Some(&0) {
            return Err(invalid());
        }
        Ok(Self(words))
    }
}

impl fmt::Display for Mask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.empty() {
            return f.write_str("0");
        }
        for (i, word) in self.0.iter().enumerate() {
            if i != 0 {
                f.write_str(":")?;
            }
            write!(f, "{word}")?;
        }
        Ok(())
    }
}
