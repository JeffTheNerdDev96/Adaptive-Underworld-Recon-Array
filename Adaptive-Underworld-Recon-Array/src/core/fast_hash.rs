// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Zero-dependency, zero-unsafe fast non-cryptographic hasher for internal
// trusted SDE and graph index tables (eliminating SipHash overhead on hot paths).

//! Fast non-cryptographic hasher (`FxHasher`) for internal trusted SDE and graph maps.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

const FX_SEED: u64 = 0x517c_c1b7_2722_0a95;

/// Fast non-cryptographic [`Hasher`] based on the FxHash multiply-rotate mix.
#[derive(Debug, Clone, Default)]
pub(crate) struct FxHasher {
    hash: u64,
}

impl FxHasher {
    /// Mix a 64-bit word into the running hash state.
    #[inline]
    fn add_to_hash(&mut self, word: u64) {
        self.hash = self.hash.rotate_left(5).bitxor(word).wrapping_mul(FX_SEED);
    }
}

trait BitXorExt {
    fn bitxor(self, rhs: Self) -> Self;
}

impl BitXorExt for u64 {
    #[inline]
    fn bitxor(self, rhs: Self) -> Self {
        self ^ rhs
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            let chunk = [
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ];
            self.add_to_hash(u64::from_ne_bytes(chunk));
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let chunk = [bytes[0], bytes[1], bytes[2], bytes[3]];
            self.add_to_hash(u64::from(u32::from_ne_bytes(chunk)));
            bytes = &bytes[4..];
        }
        if bytes.len() >= 2 {
            let chunk = [bytes[0], bytes[1]];
            self.add_to_hash(u64::from(u16::from_ne_bytes(chunk)));
            bytes = &bytes[2..];
        }
        if let Some(&b) = bytes.first() {
            self.add_to_hash(u64::from(b));
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add_to_hash(u64::from(i));
    }

    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.add_to_hash(u64::from(i));
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add_to_hash(u64::from(i));
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add_to_hash(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add_to_hash(i as u64);
    }

    #[inline]
    fn write_i32(&mut self, i: i32) {
        self.add_to_hash(i as u32 as u64);
    }

    #[inline]
    fn write_i64(&mut self, i: i64) {
        self.add_to_hash(i as u64);
    }
}

/// [`std::hash::BuildHasher`] producing [`FxHasher`] instances.
pub(crate) type FxBuildHasher = BuildHasherDefault<FxHasher>;
/// Fast internal [`HashMap`] keyed with [`FxBuildHasher`].
pub(crate) type FxHashMap<K, V> = HashMap<K, V, FxBuildHasher>;
/// Fast internal [`HashSet`] keyed with [`FxBuildHasher`].
pub(crate) type FxHashSet<T> = HashSet<T, FxBuildHasher>;
