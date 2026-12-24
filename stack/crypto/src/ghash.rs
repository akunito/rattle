//! GHASH (NIST SP 800-38D section 6.4), the hash that GCM authenticates with, without a table and
//! without a branch that depends on the data.
//!
//! GHASH multiplies by a fixed element `H` in GF(2^128), `x^128 + x^7 + x^2 + x + 1`. The usual fast ways use
//! a table indexed by secret bits or the processor's carry-less multiply (PCLMULQDQ); Rattle has
//! neither. This is the third way, from BearSSL's `ghash_ctmul64`: a carry-less multiply made of
//! ordinary integer multiplications.
//!
//! * **Carry-less product from `u64` multiplication.** An integer product adds up the partial products
//!   and carries; a carry-less one adds them mod 2. If each factor keeps only every 4th bit, the
//!   partial sums at one result bit number at most 16, so with a gap of 4 bits a sum cannot carry into
//!   the next bit that is used. Splitting each factor into its 4 residue classes of bits and combining
//!   the 16 products by class gives the low 64 bits of the carry-less product (`clmul_low`); the high
//!   64 bits are the low 64 bits of the product of the bit-reversed factors, reversed again (`clmul`).
//!   A product of two 128-bit values is 3 such 64-bit products (Karatsuba), 6 calls of `clmul_low`.
//! * **Bit order.** GCM numbers the bits of a block from the *most* significant bit of the first byte
//!   (SP 800-38D section 6.3). Each 8 bytes are read big-endian and bit-reversed, so that bit `i` of
//!   the two words is the coefficient of `x^i` and the product is the plain polynomial product.
//! * **Reduction.** The 255-bit product is folded back with `x^128 = x^7 + x^2 + x + 1`: the high half
//!   is added in shifted by 0, 1, 2 and 7, and the few bits that overflow past `x^127` once more.
//!
//! Every step is a multiplication, shift, AND or XOR, so the time does not depend on the data.
//!
//! It is proved: the text between the marks `BEGIN ghash/src/ghash.rt` and `END ghash/src/ghash.rt` is that
//! of `ghash/src/ghash.rt` without its contracts, which Rattle proves equal to the GHASH of SP 800-38D
//! (`ghash/specs/Lib.antt`); the README says what the proof covers and what was measured
//! of its timing, which is not proved. It has had no outside review.

// BEGIN ghash/src/ghash.rt, without its clauses. The test `proved::text_is_that_of_ghash_rt` checks it.
/// Bytes in a block.
const BLOCK: usize = 16;

/// The low 64 bits of the carry-less product of `x` and `y`.
fn clmul_low(x: u64, y: u64) -> u64 {
    const M0: u64 = 0x1111_1111_1111_1111;
    const M1: u64 = M0 << 1;
    const M2: u64 = M0 << 2;
    const M3: u64 = M0 << 3;
    let (x0, x1, x2, x3) = (x & M0, x & M1, x & M2, x & M3);
    let (y0, y1, y2, y3) = (y & M0, y & M1, y & M2, y & M3);
    // The product of the class i bits and the class j bits lands in class (i + j) mod 4. Only that
    // class of the result is kept: the others hold carries and the other terms' bits.
    let z0 = x0.wrapping_mul(y0) ^ x1.wrapping_mul(y3) ^ x2.wrapping_mul(y2) ^ x3.wrapping_mul(y1);
    let z1 = x0.wrapping_mul(y1) ^ x1.wrapping_mul(y0) ^ x2.wrapping_mul(y3) ^ x3.wrapping_mul(y2);
    let z2 = x0.wrapping_mul(y2) ^ x1.wrapping_mul(y1) ^ x2.wrapping_mul(y0) ^ x3.wrapping_mul(y3);
    let z3 = x0.wrapping_mul(y3) ^ x1.wrapping_mul(y2) ^ x2.wrapping_mul(y1) ^ x3.wrapping_mul(y0);
    (z0 & M0) | (z1 & M1) | (z2 & M2) | (z3 & M3)
}

/// The carry-less product of two 64-bit values as (low 64 bits, high 64 bits).
fn clmul(x: u64, y: u64) -> (u64, u64) {
    let low = clmul_low(x, y);
    // Bit `k` of the product of the reversed values is bit `126 - k` of the real product.
    let high = clmul_low(x.reverse_bits(), y.reverse_bits()).reverse_bits() >> 1;
    (low, high)
}

/// `x * y` in GF(2^128), both as (low word, high word), bit `i` being the coefficient of `x^i`.
fn mul(x: [u64; 2], y: [u64; 2]) -> [u64; 2] {
    let (lo0, hi0) = clmul(x[0], y[0]);
    let (lo2, hi2) = clmul(x[1], y[1]);
    let (lo1, hi1) = clmul(x[0] ^ x[1], y[0] ^ y[1]);
    // Karatsuba: the middle term is (x0 + x1)(y0 + y1) + x0 y0 + x1 y1.
    let (mid_lo, mid_hi) = (lo1 ^ lo0 ^ lo2, hi1 ^ hi0 ^ hi2);
    let (r0, r1, r2, r3) = (lo0, hi0 ^ mid_lo, lo2 ^ mid_hi, hi2);
    // Fold the high half (r2, r3) with x^128 = x^7 + x^2 + x + 1. The bits that the shifts push past
    // x^127 are `over`, at x^128 and up, and are folded in the same way: they are fewer than 7 bits.
    let over = (r3 >> 63) ^ (r3 >> 62) ^ (r3 >> 57);
    let over_folded = over ^ (over << 1) ^ (over << 2) ^ (over << 7);
    let lo = r0 ^ r2 ^ (r2 << 1) ^ (r2 << 2) ^ (r2 << 7) ^ over_folded;
    let hi = r1 ^ r3 ^ ((r3 << 1) | (r2 >> 63)) ^ ((r3 << 2) | (r2 >> 62)) ^ ((r3 << 7) | (r2 >> 57));
    [lo, hi]
}

/// A block as the two words of `mul`.
fn load(block: &[u8; BLOCK]) -> [u64; 2] {
    let mut a = [0u8; 8];
    let mut b = [0u8; 8];
    a.copy_from_slice(&block[..8]);
    b.copy_from_slice(&block[8..]);
    [u64::from_be_bytes(a).reverse_bits(), u64::from_be_bytes(b).reverse_bits()]
}

/// The inverse of `load`.
fn store(words: [u64; 2]) -> [u8; BLOCK] {
    let mut block = [0u8; BLOCK];
    block[..8].copy_from_slice(&words[0].reverse_bits().to_be_bytes());
    block[8..].copy_from_slice(&words[1].reverse_bits().to_be_bytes());
    block
}

/// GHASH under the hash key `H`, fed block by block.
#[derive(Clone)]
pub struct GHash {
    h: [u64; 2],
    y: [u64; 2],
}

impl GHash {
    /// A new hash with `H` (the block that is the encryption of zeros under the AES key).
    pub fn new(h: &[u8; BLOCK]) -> GHash {
        GHash { h: load(h), y: [0, 0] }
    }

    /// `Y = (Y ^ block) * H`.
    pub fn update_block(&mut self, block: &[u8; BLOCK]) {
        let b = load(block);
        self.y = mul([self.y[0] ^ b[0], self.y[1] ^ b[1]], self.h);
    }

    /// All of `data`, the last block padded with zeros if it is short. GCM pads the additional data
    /// and the ciphertext each on its own (SP 800-38D section 7.1), so this is called once for each.
    pub fn update_padded(&mut self, data: &[u8]) {
        let mut blocks = data.chunks_exact(BLOCK);
        for chunk in blocks.by_ref() {
            let mut block = [0u8; BLOCK];
            block.copy_from_slice(chunk);
            self.update_block(&block);
        }
        let rest = blocks.remainder();
        if !rest.is_empty() {
            let mut last = [0u8; BLOCK];
            last[..rest.len()].copy_from_slice(rest);
            self.update_block(&last);
        }
    }

    /// The last block, the two lengths in bits as 64-bit big-endian numbers, additional data first,
    /// and the hash. The lengths are in bytes here and must be below 2^61.
    pub fn finish(mut self, aad_len: u64, text_len: u64) -> [u8; BLOCK] {
        let mut lengths = [0u8; BLOCK];
        lengths[..8].copy_from_slice(&(aad_len * 8).to_be_bytes());
        lengths[8..].copy_from_slice(&(text_len * 8).to_be_bytes());
        self.update_block(&lengths);
        store(self.y)
    }
}
// END ghash/src/ghash.rt

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(seed: u64, n: usize) -> Vec<u8> {
        let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        (0..n)
            .map(|_| {
                x ^= x >> 12;
                x ^= x << 25;
                x ^= x >> 27;
                (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8
            })
            .collect()
    }

    fn block(seed: u64) -> [u8; 16] {
        bytes(seed, 16).try_into().unwrap()
    }

    /// Algorithm 1 of SP 800-38D section 6.3, bit by bit, on `u128`s with the bit of `x^0` at the top.
    /// It branches on the data, which is fine in a test: it is what the fast code is checked against.
    fn plain_mul(x: &[u8; 16], y: &[u8; 16]) -> [u8; 16] {
        let (x, mut v) = (u128::from_be_bytes(*x), u128::from_be_bytes(*y));
        let mut z = 0u128;
        for i in 0..128 {
            if (x >> (127 - i)) & 1 == 1 {
                z ^= v;
            }
            let lsb = v & 1;
            v >>= 1;
            if lsb == 1 {
                v ^= 0xe1u128 << 120;
            }
        }
        z.to_be_bytes()
    }

    /// The 64 by 64 carry-less product, low and high half, against shift and XOR. The operands with
    /// every bit set are the worst case of the carry argument in the module doc.
    #[test]
    fn the_carry_less_product_agrees_with_shift_and_xor() {
        fn plain(x: u64, y: u64) -> u128 {
            let mut z = 0u128;
            for i in 0..64 {
                if (y >> i) & 1 == 1 {
                    z ^= (x as u128) << i;
                }
            }
            z
        }
        let edge = [0u64, 1, u64::MAX, 1 << 63, 0x8000_0000_0000_0001, 0x1111_1111_1111_1111, 0xeeee_eeee_eeee_eeee, 0xaaaa_aaaa_aaaa_aaaa];
        for &x in &edge {
            for &y in &edge {
                let want = plain(x, y);
                assert_eq!(clmul(x, y), (want as u64, (want >> 64) as u64), "{x:#x} * {y:#x}");
            }
        }
        for seed in 0..300u64 {
            let b = bytes(seed, 16);
            let x = u64::from_le_bytes(b[..8].try_into().unwrap());
            let y = u64::from_le_bytes(b[8..].try_into().unwrap());
            let want = plain(x, y);
            assert_eq!(clmul(x, y), (want as u64, (want >> 64) as u64), "seed {seed}");
        }
    }

    #[test]
    fn a_block_is_loaded_with_the_first_bit_as_x_to_the_zero() {
        let mut one = [0u8; 16];
        one[0] = 0x80;
        assert_eq!(load(&one), [1, 0]);
        let mut last = [0u8; 16];
        last[15] = 0x01;
        assert_eq!(load(&last), [0, 1 << 63]);
        for seed in 0..20 {
            assert_eq!(store(load(&block(seed))), block(seed));
        }
    }

    /// The multiplication of the sliced code against algorithm 1 of the standard: edge blocks, the
    /// identity (the block `80 00 ..`, the polynomial 1), and 2000 random pairs.
    #[test]
    fn the_product_in_the_field_agrees_with_the_bitwise_algorithm_of_the_standard() {
        let mut one = [0u8; 16];
        one[0] = 0x80;
        let edge = [[0u8; 16], one, [0xff; 16], [0x01; 16], [0x80; 16], {
            let mut x = [0u8; 16];
            x[15] = 1;
            x
        }];
        for x in &edge {
            for y in &edge {
                assert_eq!(store(mul(load(x), load(y))), plain_mul(x, y), "{x:?} * {y:?}");
            }
        }
        for x in &edge {
            assert_eq!(store(mul(load(x), load(&one))), *x, "times one");
        }
        for seed in 0..2000u64 {
            let (x, y) = (block(2 * seed), block(2 * seed + 1));
            assert_eq!(store(mul(load(&x), load(&y))), plain_mul(&x, &y), "seed {seed}");
        }
    }

    /// The reduction on its own: products whose high half is every single bit.
    #[test]
    fn the_reduction_handles_every_bit_of_the_high_half() {
        let h = block(77);
        for bit in 0..128 {
            let mut x = [0u8; 16];
            x[bit / 8] = 0x80 >> (bit % 8);
            assert_eq!(store(mul(load(&x), load(&h))), plain_mul(&x, &h), "x^{bit}");
            assert_eq!(store(mul(load(&h), load(&x))), plain_mul(&h, &x), "x^{bit} on the right");
        }
    }

    #[test]
    fn padded_updates_and_the_length_block_follow_the_standard() {
        let h = block(5);
        for (alen, tlen) in [(0usize, 0usize), (1, 0), (0, 1), (16, 16), (17, 33), (40, 5)] {
            let (aad, text) = (bytes(alen as u64 + 1, alen), bytes(tlen as u64 + 99, tlen));
            let mut hash = GHash::new(&h);
            hash.update_padded(&aad);
            hash.update_padded(&text);
            let got = hash.finish(alen as u64, tlen as u64);
            // By hand: pad both, then the lengths in bits, a block at a time.
            let mut data = aad.clone();
            data.resize(alen.div_ceil(16) * 16, 0);
            let mut ct = text.clone();
            ct.resize(tlen.div_ceil(16) * 16, 0);
            data.extend_from_slice(&ct);
            data.extend_from_slice(&(alen as u64 * 8).to_be_bytes());
            data.extend_from_slice(&(tlen as u64 * 8).to_be_bytes());
            let mut y = [0u8; 16];
            for chunk in data.chunks(16) {
                let mut b = [0u8; 16];
                for i in 0..16 {
                    b[i] = y[i] ^ chunk[i];
                }
                y = plain_mul(&b, &h);
            }
            assert_eq!(got, y, "aad {alen} text {tlen}");
        }
    }
}

#[cfg(test)]
mod proved {
    // Rattle's `include_str!` reads no file outside `src/`, so only rustc runs this (stack/rattle.sh).
    #[cfg(panic = "unwind")]
    #[test]
    fn text_is_that_of_ghash_rt() {
        crate::proved::same_text(include_str!("ghash.rs"), include_str!("../ghash/src/ghash.rt"), "ghash/src/ghash.rt");
    }
}
