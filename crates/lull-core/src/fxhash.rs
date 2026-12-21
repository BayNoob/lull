//! Small zero-dependency non-cryptographic hasher (FxHash) for the VM's internal
//! lookup tables. Ordering is never derived from hash order, and table keys are
//! ordinary program strings/numbers (no adversarial hash-flooding threat model).

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

/// Multiply-rotate hasher (`(hash.rotate_left(5) ^ word) * SEED`).
#[derive(Default)]
pub struct FxHasher {
    hash: u64,
}

impl FxHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(SEED);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut b = bytes;
        while b.len() >= 8 {
            let word = u64::from_ne_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
            self.add(word);
            b = &b[8..];
        }
        if b.len() >= 4 {
            let word = u32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
            self.add(word as u64);
            b = &b[4..];
        }
        if b.len() >= 2 {
            let word = u16::from_ne_bytes([b[0], b[1]]);
            self.add(word as u64);
            b = &b[2..];
        }
        if let Some(&x) = b.first() {
            self.add(x as u64);
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(i as u64);
    }

    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.add(i as u64);
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(i as u64);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
}

pub type FxBuildHasher = BuildHasherDefault<FxHasher>;
pub type FxHashMap<K, V> = HashMap<K, V, FxBuildHasher>;
