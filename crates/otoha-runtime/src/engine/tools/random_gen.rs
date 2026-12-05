//! 离线密码学安全随机串生成器（UUID v4 / ULID / 随机强密码 / 随机 Hex 令牌）。
//!
//! 全部基于操作系统熵源（`rand_core::OsRng`）本地生成，不引入额外网络或外部依赖。
//!
//! 许可证：GPL-3.0-or-later

use chrono::Utc;
use rand_core::{OsRng, RngCore};

const CROCKFORD_B32: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const UPPER_ALPHA: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const LOWER_ALPHA: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
const DIGITS: &[u8] = b"23456789";
const SYMBOLS: &[u8] = b"!@#$%^&*-_+=";
const ALNUM_POOL: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
const STRONG_POOL: &[u8] =
    b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*-_+=";

/// 从指定字节池执行无模偏差（rejection sampling）均匀采样。
fn pick_uniform(pool: &[u8]) -> u8 {
    debug_assert!(!pool.is_empty() && pool.len() <= 256);
    let len = pool.len();
    let limit = (256 / len) * len;
    let mut byte = [0u8; 1];
    loop {
        OsRng.fill_bytes(&mut byte);
        let v = usize::from(byte[0]);
        if v < limit {
            return pool[v % len];
        }
    }
}

/// 生成 26 字符标准 Crockford Base32 编码的 ULID（48 位毫秒时间戳 + 80 位安全随机）。
pub fn generate_ulid() -> String {
    let ts_ms = Utc::now().timestamp_millis().max(0) as u64;
    let mut rand_bytes = [0u8; 10];
    OsRng.fill_bytes(&mut rand_bytes);

    let mut out = [0u8; 26];
    // 前 10 字符：48 位毫秒时间戳大端编码
    let mut t = ts_ms;
    for i in (0..10).rev() {
        out[i] = CROCKFORD_B32[(t & 0x1F) as usize];
        t >>= 5;
    }
    // 后 16 字符：80 位随机字节按 5-bit 切分
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut idx = 10usize;
    for b in rand_bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out[idx] = CROCKFORD_B32[((acc >> bits) & 0x1F) as usize];
            idx += 1;
        }
    }
    debug_assert_eq!(idx, 26);
    String::from_utf8(out.to_vec()).unwrap_or_default()
}

/// 生成指定长度（自动钳制至 `8..=64`）的随机密码，确保覆盖大写/小写/数字（及可选符号）并均匀洗牌。
pub fn generate_password(len: usize, with_symbols: bool) -> String {
    let n = len.clamp(8, 64);
    let pool = if with_symbols { STRONG_POOL } else { ALNUM_POOL };
    let mut buf = Vec::with_capacity(n);
    buf.push(pick_uniform(UPPER_ALPHA));
    buf.push(pick_uniform(LOWER_ALPHA));
    buf.push(pick_uniform(DIGITS));
    if with_symbols {
        buf.push(pick_uniform(SYMBOLS));
    }
    while buf.len() < n {
        buf.push(pick_uniform(pool));
    }
    // Fisher-Yates 无偏洗牌
    for i in (1..buf.len()).rev() {
        let j = sample_below(i + 1);
        buf.swap(i, j);
    }
    String::from_utf8(buf).unwrap_or_default()
}

fn sample_below(bound: usize) -> usize {
    debug_assert!(bound > 0);
    let b = bound as u32;
    let limit = u32::MAX - (u32::MAX % b);
    loop {
        let v = OsRng.next_u32();
        if v < limit {
            return (v % b) as usize;
        }
    }
}

/// 生成 `byte_len`（自动钳制至 `4..=64`）字节的小写十六进制随机令牌。
pub fn generate_hex_token(byte_len: usize) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let n = byte_len.clamp(4, 64);
    let mut raw = vec![0u8; n];
    OsRng.fill_bytes(&mut raw);
    let mut out = String::with_capacity(n * 2);
    for b in raw {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}
