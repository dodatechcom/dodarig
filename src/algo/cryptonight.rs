use std::sync::Mutex;
use aes::cipher::generic_array::GenericArray;
use aes::hazmat::cipher_round;
use tiny_keccak::keccakf;

use crate::error::Error;
use super::AlgorithmBackend;

const MEMORY: usize = 2 * 1024 * 1024; // 2 MiB
const ITERATIONS: usize = 1 << 19; // 524,288 iterations (ITER / 2)

const HEAVY_MEMORY: usize = 4 * 1024 * 1024; // 4 MiB
const HEAVY_ITERATIONS: usize = 1 << 18; // 262,144 iterations

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CryptoNightVariant {
    V0,
    V7,
    V8,
    RTO,
    Heavy,
}

pub struct CryptoNight {
    variant: CryptoNightVariant,
    scratchpad: Mutex<Vec<u8>>,
}

impl CryptoNight {
    pub fn new(variant: CryptoNightVariant) -> Self {
        let size = match variant {
            CryptoNightVariant::Heavy => HEAVY_MEMORY,
            _ => MEMORY,
        };
        Self {
            variant,
            scratchpad: Mutex::new(vec![0u8; size]),
        }
    }
}

impl AlgorithmBackend for CryptoNight {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        let mut scratchpad = self
            .scratchpad
            .lock()
            .map_err(|_| Error::Protocol("CryptoNight scratchpad lock poisoned".into()))?;
        Ok(cryptonight_hash(data, self.variant, &mut scratchpad))
    }

    fn update_seed(&mut self, _seed_hash: [u8; 32]) -> Result<(), Error> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        match self.variant {
            CryptoNightVariant::V0 => "CryptoNightV0",
            CryptoNightVariant::V7 => "CryptoNightV7",
            CryptoNightVariant::V8 => "CryptoNightV8",
            CryptoNightVariant::RTO => "CryptoNightRTO",
            CryptoNightVariant::Heavy => "CryptoNightHeavy",
        }
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        Ok(Box::new(Self::new(self.variant)))
    }
}

// ---------------------------------------------------------------------------
// Keccak-1600 (CryptoNote original padding: 0x01 .. 0x80, rate = 136 bytes)
// ---------------------------------------------------------------------------

fn keccak1600(input: &[u8]) -> [u8; 200] {
    const RATE: usize = 136;
    let mut state = [0u64; 25];

    let mut chunks = input.chunks_exact(RATE);
    for chunk in &mut chunks {
        xor_in_state(&mut state, chunk);
        keccakf(&mut state);
    }

    let rem = chunks.remainder();
    let mut last_block = [0u8; RATE];
    last_block[..rem.len()].copy_from_slice(rem);
    last_block[rem.len()] ^= 0x01;
    last_block[RATE - 1] ^= 0x80;
    xor_in_state(&mut state, &last_block);
    keccakf(&mut state);

    state_to_bytes(&state)
}

#[inline(always)]
fn xor_in_state(state: &mut [u64; 25], block: &[u8]) {
    for (i, chunk) in block.chunks_exact(8).enumerate() {
        state[i] ^= u64::from_le_bytes(chunk.try_into().unwrap());
    }
}

#[inline(always)]
fn state_to_bytes(state: &[u64; 25]) -> [u8; 200] {
    let mut out = [0u8; 200];
    for (i, &w) in state.iter().enumerate() {
        out[i * 8..(i + 1) * 8].copy_from_slice(&w.to_le_bytes());
    }
    out
}

#[inline(always)]
fn bytes_to_state(bytes: &[u8; 200]) -> [u64; 25] {
    let mut state = [0u64; 25];
    for (i, chunk) in bytes.chunks_exact(8).enumerate() {
        state[i] = u64::from_le_bytes(chunk.try_into().unwrap());
    }
    state
}

// ---------------------------------------------------------------------------
// AES-256 10-round key expansion & round helpers
// ---------------------------------------------------------------------------

const RCON: [u8; 4] = [0x01, 0x02, 0x04, 0x08];

#[rustfmt::skip]
const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

fn expand_aes256_10rounds(key: &[u8]) -> [[u8; 16]; 10] {
    let mut rk = [[0u8; 16]; 10];
    rk[0].copy_from_slice(&key[0..16]);
    rk[1].copy_from_slice(&key[16..32]);

    for i in 0..4 {
        let prev2 = rk[i * 2];
        let prev1 = rk[i * 2 + 1];

        let mut t = [
            SBOX[prev1[13] as usize] ^ RCON[i],
            SBOX[prev1[14] as usize],
            SBOX[prev1[15] as usize],
            SBOX[prev1[12] as usize],
        ];
        let mut next0 = [0u8; 16];
        for w in 0..4 {
            for b in 0..4 {
                t[b] ^= prev2[w * 4 + b];
                next0[w * 4 + b] = t[b];
            }
        }
        rk[i * 2 + 2] = next0;

        let mut t2 = [
            SBOX[next0[12] as usize],
            SBOX[next0[13] as usize],
            SBOX[next0[14] as usize],
            SBOX[next0[15] as usize],
        ];
        let mut next1 = [0u8; 16];
        for w in 0..4 {
            for b in 0..4 {
                t2[b] ^= prev1[w * 4 + b];
                next1[w * 4 + b] = t2[b];
            }
        }
        rk[i * 2 + 3] = next1;
    }

    rk
}

#[inline(always)]
fn aes_round_block(block: [u8; 16], key: [u8; 16]) -> [u8; 16] {
    let mut b = GenericArray::from(block);
    let k = GenericArray::from(key);
    cipher_round(&mut b, &k);
    b.into()
}

#[inline(always)]
fn aes_pseudo_round(data: &mut [u8; 128], rk: &[[u8; 16]; 10]) {
    for chunk in data.chunks_exact_mut(16) {
        let mut b = GenericArray::clone_from_slice(chunk);
        for key in rk {
            let k = GenericArray::from(*key);
            cipher_round(&mut b, &k);
        }
        chunk.copy_from_slice(&b);
    }
}

// ---------------------------------------------------------------------------
// CryptoNight core
// ---------------------------------------------------------------------------

#[inline(always)]
fn read_u64_le(buf: &[u8]) -> u64 {
    u64::from_le_bytes(buf[..8].try_into().unwrap())
}

#[inline(always)]
fn read_block(buf: &[u8], idx: usize) -> [u8; 16] {
    buf[idx..idx + 16].try_into().unwrap()
}

#[inline(always)]
fn write_block(buf: &mut [u8], idx: usize, block: &[u8; 16]) {
    buf[idx..idx + 16].copy_from_slice(block);
}

#[inline(always)]
fn xor_block(a: [u8; 16], b: [u8; 16]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = a[i] ^ b[i];
    }
    out
}

#[inline(always)]
fn v7_tweak_table(byte: u8) -> u8 {
    // Variant 1 (V7) byte tweak lookup:
    // index = ((tmp >> 3) & 6) | (tmp & 1) -> 0..8
    // table = 0x75312064 (4 bits per entry? No, Monero: ((0x7531 >> ((index & 3) * 4)) ...)
    // Exact Monero expression:
    // const uint8_t tmp = c[11];
    // static const uint32_t table = 0x75310;
    // const uint8_t index = (((tmp >> 3) & 6) | (tmp & 1)) << 1;
    // c[11] = tmp ^ ((table >> index) & 0x30);
    const TABLE: u32 = 0x75310;
    let index = (((byte >> 3) & 6) | (byte & 1)) << 1;
    byte ^ (((TABLE >> index) & 0x30) as u8)
}

#[inline(always)]
fn v8_shuffle_add(scratchpad: &mut [u8], addr: usize, a: [u8; 16], b0: [u8; 16], b1: [u8; 16]) {
    let mut chunk1 = read_block(scratchpad, addr ^ 0x10);
    let mut chunk2 = read_block(scratchpad, addr ^ 0x20);
    let mut chunk3 = read_block(scratchpad, addr ^ 0x30);

    let c1_0 = read_u64_le(&chunk1[0..8]).wrapping_add(read_u64_le(&b1[0..8]));
    let c1_1 = read_u64_le(&chunk1[8..16]).wrapping_add(read_u64_le(&b1[8..16]));
    chunk1[0..8].copy_from_slice(&c1_0.to_le_bytes());
    chunk1[8..16].copy_from_slice(&c1_1.to_le_bytes());

    let c2_0 = read_u64_le(&chunk2[0..8]).wrapping_add(read_u64_le(&b0[0..8]));
    let c2_1 = read_u64_le(&chunk2[8..16]).wrapping_add(read_u64_le(&b0[8..16]));
    chunk2[0..8].copy_from_slice(&c2_0.to_le_bytes());
    chunk2[8..16].copy_from_slice(&c2_1.to_le_bytes());

    let c3_0 = read_u64_le(&chunk3[0..8]).wrapping_add(read_u64_le(&a[0..8]));
    let c3_1 = read_u64_le(&chunk3[8..16]).wrapping_add(read_u64_le(&a[8..16]));
    chunk3[0..8].copy_from_slice(&c3_0.to_le_bytes());
    chunk3[8..16].copy_from_slice(&c3_1.to_le_bytes());

    write_block(scratchpad, addr ^ 0x10, &chunk3);
    write_block(scratchpad, addr ^ 0x20, &chunk1);
    write_block(scratchpad, addr ^ 0x30, &chunk2);
}

#[inline(always)]
fn v8_int_sqrt(n: u64) -> u64 {
    let mut r = (n as f64).sqrt() as u64;
    let r_sq = (r as u128).wrapping_mul(r as u128);
    let s = r_sq.wrapping_add((r as u128) << 1);
    if s < (n as u128) {
        r = r.wrapping_add(1);
    }
    r
}

fn cryptonight_hash(data: &[u8], variant: CryptoNightVariant, scratchpad: &mut [u8]) -> [u8; 32] {
    let (memory, iterations) = match variant {
        CryptoNightVariant::Heavy => (HEAVY_MEMORY, HEAVY_ITERATIONS),
        _ => (MEMORY, ITERATIONS),
    };
    cryptonight_hash_params(data, memory, iterations, variant, scratchpad)
}

pub(crate) fn cryptonight_hash_params(
    data: &[u8],
    memory: usize,
    iterations: usize,
    variant: CryptoNightVariant,
    scratchpad: &mut [u8],
) -> [u8; 32] {
    let mask = memory - 16;

    let mut state = keccak1600(data);

    // Step 1: Initialize scratchpad using 10-round AES-256 ECB
    let mut text = [0u8; 128];
    text.copy_from_slice(&state[64..192]);
    let rk_init = expand_aes256_10rounds(&state[0..32]);

    for chunk in scratchpad[..memory].chunks_exact_mut(128) {
        aes_pseudo_round(&mut text, &rk_init);
        chunk.copy_from_slice(&text);
    }

    // Step 2: Memory-hard mixing loop
    let mut a = xor_block(read_block(&state, 0), read_block(&state, 32));
    let mut b = xor_block(read_block(&state, 16), read_block(&state, 48));
    let mut b1 = xor_block(read_block(&state, 64), read_block(&state, 80));

    let tweak1_2 = if matches!(variant, CryptoNightVariant::V7 | CryptoNightVariant::RTO) {
        let s_tail = read_u64_le(&state[192..200]);
        let mut d_tail_bytes = [0u8; 8];
        if data.len() >= 43 {
            d_tail_bytes.copy_from_slice(&data[35..43]);
        } else if data.len() > 35 {
            let avail = data.len() - 35;
            d_tail_bytes[..avail].copy_from_slice(&data[35..]);
        }
        s_tail ^ u64::from_le_bytes(d_tail_bytes)
    } else {
        0
    };

    let mut division_result: u64 = read_u64_le(&state[96..104]);
    let mut sqrt_result: u64 = read_u64_le(&state[104..112]);

    for _ in 0..iterations {
        let j = (read_u64_le(&a[0..8]) as usize) & mask;
        let c = aes_round_block(read_block(scratchpad, j), a);

        if variant == CryptoNightVariant::V8 {
            v8_shuffle_add(scratchpad, j, a, b, b1);
        }

        let mut xored = xor_block(b, c);
        if matches!(variant, CryptoNightVariant::V7 | CryptoNightVariant::RTO) {
            xored[11] = v7_tweak_table(xored[11]);
        }
        write_block(scratchpad, j, &xored);

        let j2 = (read_u64_le(&c[0..8]) as usize) & mask;
        let mut d = read_block(scratchpad, j2);

        if variant == CryptoNightVariant::V8 {
            let d0 = read_u64_le(&d[0..8]) ^ (division_result ^ (sqrt_result << 32));
            d[0..8].copy_from_slice(&d0.to_le_bytes());

            let dividend = read_u64_le(&c[8..16]);
            let divisor = (read_u64_le(&c[0..8]) as u32) | 0x8000_0001;
            let q = (dividend / (divisor as u64)) as u32;
            let r = (dividend % (divisor as u64)) as u32;
            division_result = ((r as u64) << 32) | (q as u64);

            sqrt_result = v8_int_sqrt(read_u64_le(&c[0..8]).wrapping_add(division_result));

            v8_shuffle_add(scratchpad, j2, a, b, b1);
        }

        let c0 = read_u64_le(&c[0..8]) as u128;
        let d0 = read_u64_le(&d[0..8]) as u128;
        let prod = c0 * d0;
        let hi = (prod >> 64) as u64;
        let lo = prod as u64;

        let a0 = read_u64_le(&a[0..8]).wrapping_add(hi);
        let mut a1 = read_u64_le(&a[8..16]).wrapping_add(lo);
        a[0..8].copy_from_slice(&a0.to_le_bytes());
        a[8..16].copy_from_slice(&a1.to_le_bytes());

        write_block(scratchpad, j2, &a);
        if matches!(variant, CryptoNightVariant::V7 | CryptoNightVariant::RTO) {
            a1 ^= tweak1_2;
            let mut patched = a;
            patched[8..16].copy_from_slice(&a1.to_le_bytes());
            write_block(scratchpad, j2, &patched);
        }

        a = xor_block(a, d);
        b1 = b;
        b = c;
    }

    // Step 3: Finalize scratchpad XOR-fold
    text.copy_from_slice(&state[64..192]);
    let rk_final = expand_aes256_10rounds(&state[32..64]);

    for chunk in scratchpad[..memory].chunks_exact(128) {
        for i in 0..128 {
            text[i] ^= chunk[i];
        }
        aes_pseudo_round(&mut text, &rk_final);
    }

    state[64..192].copy_from_slice(&text);
    let mut state_u64 = bytes_to_state(&state);
    keccakf(&mut state_u64);
    let final_state = state_to_bytes(&state_u64);

    // Step 4: Final 256-bit hash selected by final_state[0] & 3
    match final_state[0] & 3 {
        0 => {
            use blake_hash::Digest as _;
            let mut hasher = blake_hash::Blake256::new();
            hasher.update(&final_state);
            hasher.finalize().into()
        }
        1 => {
            use groestl::Digest as _;
            let mut hasher = groestl::Groestl256::new();
            hasher.update(&final_state);
            hasher.finalize().into()
        }
        2 => {
            use jh::Digest as _;
            let mut hasher = jh::Jh256::new();
            hasher.update(&final_state);
            hasher.finalize().into()
        }
        _ => {
            use skein::Digest as _;
            let mut hasher = skein::Skein512_256::new();
            hasher.update(&final_state);
            hasher.finalize().into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cryptonight_v0_deterministic() {
        let cn = CryptoNight::new(CryptoNightVariant::V0);
        assert_eq!(cn.name(), "CryptoNightV0");
        let h1 = cn.calculate_hash(b"This is a test").unwrap();
        let h2 = cn.calculate_hash(b"This is a test").unwrap();
        assert_eq!(h1, h2);
        assert_ne!(h1, [0u8; 32]);
    }

    #[test]
    fn cryptonight_variants_differ_and_fork() {
        let input = [0x42u8; 76];
        let v0 = CryptoNight::new(CryptoNightVariant::V0);
        let v7 = CryptoNight::new(CryptoNightVariant::V7);
        let v8 = CryptoNight::new(CryptoNightVariant::V8);

        let h0 = v0.calculate_hash(&input).unwrap();
        let h7 = v7.calculate_hash(&input).unwrap();
        let h8 = v8.calculate_hash(&input).unwrap();

        assert_ne!(h0, h7);
        assert_ne!(h7, h8);
        assert_ne!(h0, h8);

        let forked = v8.fork().unwrap();
        assert_eq!(forked.name(), "CryptoNightV8");
        assert_eq!(forked.calculate_hash(&input).unwrap(), h8);
    }
}
