//! Fanqie 6.1.7 request signing.
//!
//! The five headers (`x-gorgon`, `x-helios`, `x-medusa`, `x-khronos`, `f13`)
//! are ported from the Apache-2.0 `ohbit/fanqie-dl` implementation. The port
//! keeps the protocol constants and algorithm shape, but exposes a small Rust
//! API so callers cannot accidentally log signatures or device secrets.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use rand::RngCore;

use crate::crypto::{md5, md5_hex, sm3};
use crate::signer_consts::*;

const MASK32: u32 = 0xFFFF_FFFF;
const APP_ID: &str = "1967";
const CHANNEL_ID: &str = "1588093228";
const GORGON_SDK_VERSION: u32 = 67_503_104;

const AES_CON2: [[usize; 4]; 4] = [
    [1, 0, 2, 3],
    [2, 0, 3, 1],
    [0, 1, 3, 2],
    [1, 0, 2, 3],
];
const AES_ORDER: [[usize; 16]; 4] = [
    [0, 9, 14, 11, 4, 13, 2, 7, 8, 1, 6, 15, 12, 5, 10, 3],
    [0, 9, 14, 15, 4, 13, 2, 7, 8, 1, 6, 3, 12, 5, 10, 11],
    [0, 9, 14, 7, 4, 13, 2, 11, 8, 1, 6, 3, 12, 5, 10, 15],
    [0, 9, 14, 11, 4, 13, 2, 7, 8, 1, 6, 15, 12, 5, 10, 3],
];
const AES_INIT_WORD: [u32; 4] = [0xCA02_5DDC, 0x823D_C546, 0xC942_0583, 0xC298_225F];

/// Entropy values that participate in the signature.
///
/// Production callers should use [`Entropy::random`]. Tests can set fixed
/// values to compare against published vectors.
#[derive(Debug, Clone, Copy)]
pub struct Entropy {
    pub env_launch: u32,
    pub env_pid: u32,
    pub now_secs: u32,
    pub message_random: u32,
    pub random: u32,
    pub packed_random: u32,
    pub gorgon_random: u32,
    pub helios_random: u32,
}

impl Entropy {
    /// Draw entropy from the operating system.
    pub fn random(now_millis: i64) -> Self {
        let mut buf = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut buf);
        let n = u64::from_le_bytes(buf[0..8].try_into().expect("fixed slice"));
        Self {
            env_launch: 100 + (n % 21) as u32,
            env_pid: 10_001 + (u16::from_le_bytes([buf[8], buf[9]]) as u32 % 2000),
            now_secs: (now_millis / 1000) as u32,
            message_random: u32::from_le_bytes(buf[0..4].try_into().expect("fixed slice")),
            random: u32::from_le_bytes(buf[4..8].try_into().expect("fixed slice")),
            packed_random: u32::from_le_bytes(buf[8..12].try_into().expect("fixed slice")),
            gorgon_random: u16::from_le_bytes([buf[12], buf[13]]) as u32,
            helios_random: u32::from_le_bytes(buf[12..16].try_into().expect("fixed slice")),
        }
    }
}

/// A signed request.
#[derive(Clone)]
pub struct SignedRequest {
    pub query: String,
    pub ticket: i64,
    pub headers: BTreeMap<String, String>,
}

impl fmt::Debug for SignedRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SignedRequest")
            .field("query", &"[redacted]")
            .field("ticket", &self.ticket)
            .field(
                "header_names",
                &self.headers.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// Sign a Fanqie app request.
///
/// `pairs` retain their order; `ts` and `_rticket` are appended internally.
/// `body` is `None` for GET requests. The returned headers intentionally omit
/// the User-Agent/Cookie headers, which are transport concerns.
pub fn sign_request(
    path: &str,
    pairs: &[(String, String)],
    now_millis: i64,
    device_id: &str,
    version_name: &str,
    body: Option<&[u8]>,
    entropy: Option<Entropy>,
) -> SignedRequest {
    let mut ent = entropy.unwrap_or_else(|| Entropy::random(now_millis));
    let has_body = body.is_some();
    let body_md5 = body.map(md5).unwrap_or([0u8; 16]);

    let mut ticket = 0i64;
    let mut khronos = 0u32;
    let mut query = String::new();
    for offset in 0..32i64 {
        ticket = now_millis + offset;
        khronos = ((ticket / 1000) as u32) & MASK32;
        let mut with_ticket = pairs.to_vec();
        with_ticket.push(("ts".to_string(), khronos.to_string()));
        with_ticket.push(("_rticket".to_string(), ticket.to_string()));
        query = encode_query(&with_ticket);
        let digest = sm3(query.as_bytes());
        if branch_of(digest, body_md5, le32(khronos)) != 1 {
            break;
        }
    }

    if ent.now_secs == 0 {
        ent.now_secs = khronos;
    }

    let raw_url = format!("https://reading.snssdk.com{path}?{query}");
    let mut headers = BTreeMap::new();
    headers.insert(
        "Accept".to_string(),
        "application/json; charset=utf-8,application/x-protobuf".to_string(),
    );
    headers.insert("x-xs-from-web".to_string(), "0".to_string());
    headers.insert("x-ss-req-ticket".to_string(), ticket.to_string());
    headers.insert("x-tt-request-tag".to_string(), "t=0;n=0".to_string());
    headers.insert("sdk-version".to_string(), "2".to_string());
    headers.insert("passport-sdk-version".to_string(), "50561".to_string());
    headers.insert(
        "x-vc-bdturing-sdk-version".to_string(),
        "3.7.2.cn".to_string(),
    );
    headers.insert("x-khronos".to_string(), khronos.to_string());
    headers.insert(
        "x-ladon".to_string(),
        base64::engine::general_purpose::STANDARD.encode(be32(khronos)),
    );
    headers.insert(
        "x-argus".to_string(),
        base64::engine::general_purpose::STANDARD.encode(le32(khronos)),
    );
    headers.insert(
        "x-gorgon".to_string(),
        x_gorgon(&query, body, has_body, khronos, ent.gorgon_random),
    );
    headers.insert(
        "x-helios".to_string(),
        assemble_helios(khronos, ent.helios_random),
    );
    headers.insert(
        "x-medusa".to_string(),
        assemble_medusa(
            &raw_url,
            body,
            has_body,
            khronos,
            device_id,
            version_name,
            &ent,
        ),
    );
    headers.insert("x-tt-dt".to_string(), String::new());
    if let Some(body) = body {
        headers.insert(
            "Content-Type".to_string(),
            "application/json; charset=UTF-8".to_string(),
        );
        headers.insert("x-ss-stub".to_string(), md5_hex(body).to_uppercase());
    }

    SignedRequest {
        query,
        ticket,
        headers,
    }
}

/// Current Unix milliseconds.
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn rol32(v: u32, n: u32) -> u32 {
    v.rotate_left(n & 31)
}

fn ror32(v: u32, n: u32) -> u32 {
    v.rotate_right(n & 31)
}

fn ror64(v: u64, n: u32) -> u64 {
    v.rotate_right(n & 63)
}

fn add64(a: u64, b: u64) -> u64 {
    a.wrapping_add(b)
}

fn bit_reverse(v: u8) -> u8 {
    v.reverse_bits()
}

fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

fn be32(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

fn le64(v: u64) -> [u8; 8] {
    v.to_le_bytes()
}

fn get_iv(mut value: u32, data: &[u8]) -> u32 {
    for (i, b) in data.iter().copied().enumerate() {
        if i & 1 == 0 {
            value = ((value >> 4) ^ value ^ value.wrapping_shl(6) ^ b as u32) & MASK32;
        } else {
            let inner = ((value >> 7) ^ value ^ ((b as u32) | value.wrapping_shl(12))) & MASK32;
            value = !inner;
        }
    }
    value & MASK32
}

fn sum_md5(data: &[u8]) -> u32 {
    let mut check = 0x2022_0420u32;
    for i in 0..12 {
        let temp = if i & 1 == 0 {
            (check >> 3) ^ check
        } else {
            (check >> 5) ^ check
        };
        if i & 1 == 0 {
            check = (data[i] as u32) ^ check.wrapping_shl(7);
        } else {
            check = !((data[i] as u32) | check.wrapping_shl(11));
        }
        check ^= temp;
    }
    ((check | 4) ^ 0x0100_0000) & MASK32
}

fn encode_component(value: &str) -> String {
    const UNRESERVED: &[u8] = b"-_.!~*'()";
    let mut out = String::with_capacity(value.len());
    for b in value.as_bytes() {
        if b.is_ascii_alphanumeric() || UNRESERVED.contains(b) {
            out.push(*b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{b:02X}"));
        }
    }
    out
}

fn encode_query(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode_component(k), encode_component(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn branch_of(query: [u8; 32], body_md5: [u8; 16], ts: [u8; 4]) -> u32 {
    let mut iv = get_iv(0x2023_0928, &query);
    iv = get_iv(iv, &body_md5);
    iv = get_iv(iv, &ts);
    let low = iv & 15;
    low - ((low * 171) >> 9) * 3
}

fn x_gorgon(
    query: &str,
    body: Option<&[u8]>,
    has_body: bool,
    khronos: u32,
    rand: u32,
) -> String {
    let query_md5 = md5(query.as_bytes());
    let body_md5 = if has_body {
        md5(body.unwrap_or_default())
    } else {
        [0u8; 16]
    };
    let mut payload = Vec::with_capacity(16);
    payload.extend_from_slice(&query_md5[..4]);
    payload.extend_from_slice(&body_md5[..4]);
    payload.extend_from_slice(&[0, 0, 0, 0]);
    payload.extend_from_slice(&le32(GORGON_SDK_VERSION));
    payload.extend_from_slice(&be32(khronos));

    let r = rand & MASK32;
    let key = [
        0x4A,
        0x40,
        0x16,
        (r >> 8) as u8,
        0x47,
        0x6C,
        0x01,
        r as u8,
    ];
    let mut out = rc4_gorgon(&payload, &key);
    let n = out.len();
    for i in 0..n {
        let value = out[i];
        let swapped = value.rotate_left(4);
        let nxt = if i + 1 < n { out[i + 1] } else { out[0] };
        out[i] = !(bit_reverse(nxt ^ swapped) ^ 20);
    }
    let mut result = vec![0x84, 0x04, r as u8, (r >> 8) as u8, 0x40, 0x01];
    result.extend_from_slice(&out);
    hex::encode(result)
}

fn rc4_gorgon(data: &[u8], key: &[u8]) -> Vec<u8> {
    let mut s = [0u8; 256];
    for (i, v) in s.iter_mut().enumerate() {
        *v = i as u8;
    }
    let mut j = 0usize;
    for i in 0..256 {
        j = (j + s[i] as usize + key[i % key.len()] as usize) & 255;
        s[i] = s[j];
    }
    let mut out = vec![0u8; data.len()];
    let mut i = 0usize;
    let mut j = 0usize;
    for (n, byte) in data.iter().copied().enumerate() {
        i = (i + 1) & 255;
        let x = s[i];
        j = (j + x as usize) & 255;
        let y = s[j];
        s[i] = y;
        out[n] = byte ^ s[(y as usize + y as usize) & 255];
    }
    out
}

fn diffuse(words: [u64; 4]) -> [u64; 35] {
    let mut table = [0u64; 35];
    table[0] = words[0];
    let mut b0 = words[0];
    let mut b8 = words[1];
    let mut queue = vec![words[2], words[3]];
    for i in 0..34u64 {
        let mut x8 = add64(ror64(b8, 8), b0) ^ i;
        queue.push(x8);
        x8 ^= ror64(b0, 61);
        table[i as usize + 1] = x8;
        b0 = x8;
        b8 = queue.remove(0);
    }
    table
}

fn helios_pad(khronos: u32) -> Vec<u8> {
    let text = format!("{}-{}-{}", khronos & MASK32, CHANNEL_ID, APP_ID);
    let text = text.as_bytes();
    let fill = 16 - (text.len() % 16);
    let size = ((text.len() + 1 + 15) / 16) * 16;
    let mut out = vec![fill as u8; size];
    out[..text.len()].copy_from_slice(text);
    out
}

fn assemble_helios(khronos: u32, rand: u32) -> String {
    let r = rand & MASK32;
    let mut seed = le32(r).to_vec();
    seed.extend_from_slice(APP_ID.as_bytes());
    let digest = md5(&seed);
    let ascii_hex = hex::encode(digest);
    let words = [
        u64::from_le_bytes(ascii_hex[0..8].as_bytes().try_into().expect("8 bytes")),
        u64::from_le_bytes(ascii_hex[8..16].as_bytes().try_into().expect("8 bytes")),
        u64::from_le_bytes(ascii_hex[16..24].as_bytes().try_into().expect("8 bytes")),
        u64::from_le_bytes(ascii_hex[24..32].as_bytes().try_into().expect("8 bytes")),
    ];
    let table = diffuse(words);
    let padded = helios_pad(khronos);
    let mut blocks = Vec::new();
    for chunk in padded.chunks(16) {
        let mut a = u64::from_le_bytes(chunk[0..8].try_into().expect("8 bytes"));
        let mut b = u64::from_le_bytes(chunk[8..16].try_into().expect("8 bytes"));
        for t in table.iter().take(34) {
            b = *t ^ add64(a, ror64(b, 8));
            a = b ^ ror64(a, 61);
        }
        blocks.extend_from_slice(&le64(a));
        blocks.extend_from_slice(&le64(b));
    }
    let mut out = le32(r).to_vec();
    out.extend_from_slice(&blocks);
    base64::engine::general_purpose::STANDARD.encode(out)
}

fn varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value > 127 {
        out.push((value as u8 & 127) | 128);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

fn proto_key(tag: u32, wire: u32) -> Vec<u8> {
    varint(((tag << 3) | wire) as u64)
}

fn proto_bytes(tag: u32, body: &[u8]) -> Vec<u8> {
    if body.is_empty() {
        return Vec::new();
    }
    let mut out = proto_key(tag, 2);
    out.extend_from_slice(&varint(body.len() as u64));
    out.extend_from_slice(body);
    out
}

fn proto_string(tag: u32, value: &str) -> Vec<u8> {
    proto_bytes(tag, value.as_bytes())
}

fn zigzag(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

fn proto_sint(tag: u32, value: i64) -> Vec<u8> {
    let mut out = proto_key(tag, 0);
    out.extend_from_slice(&varint(zigzag(value)));
    out
}

fn proto_float(tag: u32, value: f32) -> Vec<u8> {
    let mut out = proto_key(tag, 5);
    out.extend_from_slice(&value.to_le_bytes());
    out
}

fn medusa_sbox() -> &'static [u8] {
    static SBOX: OnceLock<Vec<u8>> = OnceLock::new();
    SBOX.get_or_init(|| {
        base64::engine::general_purpose::STANDARD
            .decode(MEDUSA_SBOX_B64)
            .expect("embedded sbox is valid base64")
    })
}

fn expand_aes(key: &[u8; 16], word: usize) -> [[u8; 4]; 12] {
    let init = AES_INIT_WORD[word];
    let box_ = &medusa_sbox()[word * 256..word * 256 + 256];
    let initial = le32(init);
    let mut expanded = [0u8; 48];
    for i in 0..16 {
        expanded[i] = initial[i % 4] ^ key[i];
    }
    let mut rounds = 8u32;
    for i in 4..12usize {
        let at = 4 * (i - 1);
        let mut a = expanded[at];
        let mut b = expanded[at + 1];
        let mut c = expanded[at + 2];
        let mut d = expanded[at + 3];
        if i & 3 == 0 {
            let t = (((init >> (rounds & 24)) ^ box_[b as usize] as u32) & 255) as u8;
            b = box_[c as usize];
            c = box_[d as usize];
            d = box_[a as usize];
            a = t;
        }
        rounds = (rounds + 2) & MASK32;
        expanded[at + 4] = a ^ expanded[at - 12];
        expanded[at + 5] = b ^ expanded[at - 11];
        expanded[at + 6] = c ^ expanded[at - 10];
        expanded[at + 7] = d ^ expanded[at - 9];
    }
    let mut keys = [[0u8; 4]; 12];
    for i in 0..12 {
        keys[i].copy_from_slice(&expanded[i * 4..i * 4 + 4]);
    }
    keys
}

fn add_con(state: &mut [[u8; 4]; 4], keys: &[[u8; 4]], con2: [usize; 4]) {
    for i in 0..4 {
        for j in 0..4 {
            state[i][j] ^= keys[i][con2[j]];
        }
    }
}

fn aes_sub(box_: &[u8], state: &mut [[u8; 4]; 4], con2: [usize; 4]) {
    for i in 0..4 {
        for j in 0..4 {
            state[i][j] = box_[state[i][j] as usize];
        }
    }
    let old = *state;
    for i in 0..4 {
        state[i] = old[con2[i]];
    }
}

fn aes_shift(order: [usize; 16], state: &mut [[u8; 4]; 4]) {
    let flat = [
        state[0][0], state[0][1], state[0][2], state[0][3],
        state[1][0], state[1][1], state[1][2], state[1][3],
        state[2][0], state[2][1], state[2][2], state[2][3],
        state[3][0], state[3][1], state[3][2], state[3][3],
    ];
    for i in 0..16 {
        state[i / 4][i % 4] = flat[order[i]];
    }
}

fn aes_shift_con(state: &mut [[u8; 4]; 4], con2: [usize; 4]) {
    let old = *state;
    for i in 0..4 {
        for j in 0..4 {
            state[i][j] = old[i][con2[j]];
        }
    }
}

fn xt(x: u8) -> u8 {
    if x & 128 != 0 {
        (x << 1) ^ 0x1B
    } else {
        x << 1
    }
}

fn mix_columns(state: &mut [[u8; 4]; 4]) {
    for i in 0..4 {
        let t = state[0][i] ^ state[1][i] ^ state[2][i] ^ state[3][i];
        let u = state[0][i];
        state[0][i] ^= t ^ xt(state[0][i] ^ state[1][i]);
        state[1][i] ^= t ^ xt(state[1][i] ^ state[2][i]);
        state[2][i] ^= t ^ xt(state[2][i] ^ state[3][i]);
        state[3][i] ^= t ^ xt(state[3][i] ^ u);
    }
}

fn aes_block(
    box_: &[u8],
    con2: [usize; 4],
    order: [usize; 16],
    keys: &[[u8; 4]; 12],
    value: &[u8],
) -> [u8; 16] {
    let mut state = [[0u8; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            state[i][j] = value[i * 4 + j];
        }
    }
    add_con(&mut state, &keys[0..4], con2);
    for round in 1..=2 {
        aes_sub(box_, &mut state, con2);
        aes_shift(order, &mut state);
        if round == 1 {
            aes_shift_con(&mut state, con2);
            mix_columns(&mut state);
        }
        add_con(&mut state, &keys[round * 4..round * 4 + 4], con2);
    }
    for i in 0..4 {
        for j in 0..4 {
            state[i][j] ^= keys[4 + i][j];
        }
    }
    let mut out = [0u8; 16];
    for i in 0..4 {
        for j in 0..4 {
            out[i * 4 + j] = state[i][j];
        }
    }
    out
}

fn aes_encrypt(data: &[u8], iv: &[u8; 16], khronos: u32) -> Vec<u8> {
    let mut source = data.to_vec();
    let mut plaintext = [0u8; 32];
    for i in 0..31 {
        let at = i * 8;
        let n0 = (source[at] >> 4) & 2;
        let n1 = n0 | (source[at + 1] & 64);
        let n2 = n1 | ((source[at + 2] >> 2) & 1);
        let n3 = n2 | ((source[at + 3] << 3) & 128);
        let n4 = n3 | ((source[at + 4] >> 1) & 4);
        let n5 = n4 | ((source[at + 5] << 3) & 16);
        let n6 = n5 | ((source[at + 6] << 5) & 32);
        plaintext[i] = n6 | ((source[at + 7] >> 4) & 8);
    }
    plaintext[31] = 1;

    let word = (khronos & 3) as usize;
    let box_ = &medusa_sbox()[word * 256..word * 256 + 256];
    let con2 = AES_CON2[word];
    let order = AES_ORDER[word];
    let keys = expand_aes(
        &hex::decode(MEDUSA_AES_KEY_HEX)
            .expect("embedded AES key")
            .try_into()
            .expect("AES-128 key"),
        word,
    );
    let mut previous = *iv;
    let mut block_bytes = [0u8; 32];
    for (index, off) in [0usize, 16].into_iter().enumerate() {
        let mixed: Vec<u8> = plaintext[off..off + 16]
            .iter()
            .zip(previous.iter())
            .map(|(a, b)| a ^ b)
            .collect();
        let value = aes_block(box_, con2, order, &keys, &mixed);
        block_bytes[index * 16..index * 16 + 16].copy_from_slice(&value);
        previous = value;
    }

    for i in 0..31 {
        let at = i * 8;
        let k = block_bytes[i];
        source[at] = (source[at] & 0xDF) | ((k << 4) & 32);
        source[at + 1] = (source[at + 1] & 0xBF) | (k & 64);
        source[at + 2] = (source[at + 2] & 0xFB) | ((k << 2) & 4);
        source[at + 3] = (source[at + 3] & 0xEF) | ((k >> 3) & 16);
        source[at + 4] = (source[at + 4] & 0xF7) | ((k.wrapping_add(k)) & 8);
        source[at + 5] = (source[at + 5] & 0xFD) | ((k >> 3) & 2);
        source[at + 6] = (source[at + 6] & 0xFE) | ((k >> 5) & 1);
        source[at + 7] = (source[at + 7] & 0x7F) | ((k << 4) & 128);
    }
    let mut out = vec![block_bytes[31]];
    out.extend_from_slice(&source);
    out
}

fn xmxor(data: &[u8], key: &[u8]) -> Vec<u8> {
    let n = data.len();
    let mut encoded = vec![0u8; n];
    for i in 0..n {
        let at = (i * 4) & 28;
        let d0 = key[at];
        let d1 = key[at + 1];
        let mut d2 = (data[i].rotate_left(4).wrapping_add(d0)) & 0xFF;
        d2 = (!d2) ^ d1;
        d2 = d2.rotate_left(3);
        d2 = d2.wrapping_add(d1) & 0xFF;
        d2 ^= d0;
        encoded[n - i - 1] = !d2;
    }
    let last = encoded[n - 1] ^ encoded[n - 2];
    let first = encoded[0];
    encoded[0] = (!last).wrapping_add(first);
    encoded[1] = (encoded[0] ^ encoded[n - 1] ^ 254u8).wrapping_add(encoded[1]);
    let shifted = encoded[1].rotate_left(3);
    let fix2 = (last.wrapping_sub(first)) ^ (shifted ^ 2);
    encoded[2] = encoded[2].wrapping_add(fix2);
    for i in 0..n.saturating_sub(4) {
        let sh = encoded[i + 2].rotate_left(3);
        let temp = sh ^ encoded[i + 1] ^ (((i + 3) & 0xFF) as u8);
        encoded[i + 3] = (!temp).wrapping_add(encoded[i + 3]);
    }
    encoded[n - 1] ^= encoded[n - 2];
    let mut sum = 0u8;
    for b in encoded.iter().skip(1) {
        sum = sum.wrapping_add(*b);
    }
    encoded[0] = (encoded[0] ^ encoded[1]).wrapping_add(sum);
    encoded
}

fn key_hash(sign_key: &[u8], rand: u32) -> ([u8; 32], [u8; 4]) {
    let r = rand & MASK32;
    let mut material = Vec::new();
    material.extend_from_slice(sign_key);
    material.extend_from_slice(&le32(r));
    material.extend_from_slice(sign_key);
    let digest = sm3(&material);
    let d1 = (r >> 16) & 255;
    let mut d2 = ((d1 << 11) | (r >> 24)) & MASK32;
    d2 ^= d1 >> 5;
    d2 ^= d1;
    d2 = !d2;
    (digest, le32(d2))
}

fn device_proto(device_id: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(proto_sint(1, 1));
    out.extend(proto_sint(2, 2));
    out.extend(proto_string(3, APP_ID));
    out.extend(proto_string(4, device_id));
    out.extend(proto_string(5, "Ai6svO3PyrwDOUSmO6ZcResxu"));
    out.extend(proto_string(6, "!noperm!"));
    out.extend(proto_sint(7, -888_888));
    out.extend(proto_sint(8, -888_888));
    out.extend(proto_sint(9, 3));
    out.extend(proto_sint(10, -888_888));
    out.extend(proto_string(11, "!notset!"));
    out.extend(proto_string(12, "Asia/Shanghai,8"));
    out.extend(proto_string(13, "zh_CN"));
    out.extend(proto_sint(14, 4));
    out.extend(proto_float(16, 255.24993896484375));
    out.extend(proto_float(17, 35.58599090576172));
    out.extend(proto_float(18, 3.467449188232422));
    out.extend(proto_float(19, 3.467449188232422));
    out.extend(proto_float(20, 255.1754913330078));
    out.extend(proto_float(21, 42.17544174194336));
    out.extend(proto_string(22, "16"));
    out.extend(proto_sint(23, 41));
    out.extend(proto_sint(24, 36));
    out.extend(proto_sint(25, 1_728_388_016_635));
    out.extend(proto_sint(26, 1_728_388_016_635));
    out.extend(proto_sint(27, 1_728_388_016_635));
    out.extend(proto_sint(28, 1_728_388_016_637));
    out.extend(proto_sint(29, -1));
    out.extend(proto_string(30, "25053RT47C"));
    out.extend(proto_string(31, "Redmi"));
    out.extend(proto_string(32, "25053RT47C"));
    out.extend(proto_string(33, "25053RT47C"));
    out.extend(proto_string(34, "Xiaomi"));
    out.extend(proto_string(35, "Redmi"));
    out.extend(proto_string(36, "Redmi"));
    out.extend(proto_sint(38, 31));
    out
}

fn assemble_medusa(
    raw_url: &str,
    body: Option<&[u8]>,
    has_body: bool,
    khronos: u32,
    device_id: &str,
    version_name: &str,
    entropy: &Entropy,
) -> String {
    let body_md5 = if has_body {
        md5(body.unwrap_or_default())
    } else {
        [0u8; 16]
    };
    let query_raw = raw_url.split_once('?').map(|(_, q)| q).unwrap_or("");
    let query_sm3 = sm3(query_raw.as_bytes());
    let ts = le32(khronos);
    let query_body_ts = hash_f13(query_sm3, body_md5, ts, khronos);
    let check = (((query_sm3[0] as u32 & 63) << 14)
        | 0x1800_0001
        | ((query_body_ts[0] as u32 & 63) << 8))
        & MASK32;

    let mut nested = Vec::new();
    for (tag, value) in [(1, 111i64), (2, 10), (3, 694_367), (5, 586_952_199)] {
        nested.extend(proto_sint(tag, value));
    }
    let mut nested13 = Vec::new();
    for (tag, value) in [
        (1, entropy.now_secs as i64),
        (2, -2),
        (4, 200),
    ] {
        nested13.extend(proto_sint(tag, value));
    }
    let mut env = Vec::new();
    env.extend(proto_sint(1, entropy.env_launch as i64));
    env.extend(proto_sint(2, 146_331_399));
    env.extend(proto_sint(3, 146_331_396));
    env.extend(proto_sint(5, 7));
    env.extend(proto_string(6, "v04.06.04.03-bugfix"));
    env.extend(proto_sint(7, entropy.env_pid as i64));
    env.extend(proto_bytes(12, &device_proto(device_id)));
    env.extend(proto_bytes(13, &nested13));
    env.extend(proto_string(14, version_name));

    let mut query_hash_material = Vec::new();
    query_hash_material.extend_from_slice(query_raw.as_bytes());
    query_hash_material.extend_from_slice(&body_md5);
    query_hash_material.extend_from_slice(b"none");
    let query_hash = sm3(&query_hash_material);
    let fixed1 = hex::decode("f7e85ffad7d7dc3bd62ac87057cf6118").expect("fixed1");
    let fixed2 = hex::decode("4001000000000000").expect("fixed2");

    let mut message = Vec::new();
    message.extend(proto_bytes(1, &fixed1));
    message.extend(proto_sint(2, 3));
    message.extend(proto_sint(3, entropy.message_random as i64));
    message.extend(proto_string(4, APP_ID));
    message.extend(proto_string(5, device_id));
    message.extend(proto_string(6, CHANNEL_ID));
    message.extend(proto_string(7, version_name));
    message.extend(proto_string(8, "v04.06.04-ml-android"));
    message.extend(proto_sint(9, 67_503_104));
    message.extend(proto_bytes(10, &fixed2));
    message.extend(proto_sint(12, khronos as i64));
    message.extend(proto_bytes(13, &query_body_ts));
    message.extend(proto_bytes(14, &query_sm3[..6]));
    message.extend(proto_bytes(15, &nested));
    message.extend(proto_string(16, "AXYQOS6n2m60x1fVZHIrH3iol"));
    message.extend(proto_sint(17, khronos as i64));
    message.extend(proto_bytes(19, &query_hash));
    message.extend(proto_string(20, "none"));
    message.extend(proto_sint(21, 312));
    message.extend(proto_bytes(23, &env));
    message.extend(proto_string(
        24,
        "{\"cmr\":16777216,\"cmr2\":16777216,\"un_h\":1879194040,\"vpn\":0,\"kd\":0,\"fkd\":3672518972,\"pd\":-1872573247,\"dyn\":\"\",\"do\":0,\"tk\":true}",
    ));

    let sign_key = hex::decode(MEDUSA_SIGN_KEY_HEX).expect("sign key");
    let (h, seed) = key_hash(&sign_key, entropy.random & MASK32);
    let mut transformed = fixed2.clone();
    transformed.extend_from_slice(&xmxor(&message, &h));
    transformed.reverse();
    for i in 0..transformed.len() {
        transformed[i] ^= seed[3 - (i & 3)];
    }

    let mut packed = Vec::new();
    packed.push(0x35);
    packed.extend_from_slice(&le32(entropy.packed_random & MASK32));
    packed.extend_from_slice(&le32(check));
    packed.extend_from_slice(&transformed);
    packed.push((entropy.random >> 16) as u8);
    packed.push((entropy.random >> 24) as u8);
    let aes_iv: [u8; 16] = hex::decode(MEDUSA_AES_IV_HEX)
        .expect("AES IV")
        .try_into()
        .expect("16 bytes");
    let encrypted = aes_encrypt(&packed, &aes_iv, khronos & MASK32);
    let version = hex::decode("03000000f7e85ffad7d7dc3bd62ac87057cf6118").expect("version");
    let mut prefix = [0u8; 20];
    for i in 0..5 {
        let v = u32::from_le_bytes(version[i * 4..i * 4 + 4].try_into().expect("4 bytes"));
        prefix[i * 4..i * 4 + 4].copy_from_slice(&le32(v ^ (khronos & MASK32)));
    }
    let mut out = prefix.to_vec();
    out.push((entropy.random & 255) as u8);
    out.push(((entropy.random >> 8) & 255) as u8);
    out.push(0);
    out.push(1);
    out.extend_from_slice(&encrypted);
    base64::engine::general_purpose::STANDARD.encode(out)
}

fn hash_f13(query_sm3: [u8; 32], body_md5: [u8; 16], ts: [u8; 4], khronos: u32) -> Vec<u8> {
    let mut iv = get_iv(0x2023_0928, &query_sm3);
    iv = get_iv(iv, &body_md5);
    iv = get_iv(iv, &ts);
    let low = iv & 15;
    let iv_v0 = (low * 171) >> 9;
    let branch = low - iv_v0 * 3;
    if branch == 2 {
        return branch2_f13(iv, query_sm3, body_md5, ts, khronos & MASK32);
    }
    if branch != 0 {
        let mut summed = Vec::new();
        summed.extend_from_slice(&query_sm3);
        summed.extend_from_slice(&body_md5);
        let mut out = query_sm3[..16].to_vec();
        out.extend_from_slice(&body_md5);
        out.extend_from_slice(&le32(sum_md5(&summed)));
        return out;
    }
    branch0_f13(query_sm3, body_md5, ts, khronos & MASK32, iv_v0)
}

fn expand_words(data: &[u8]) -> [u32; 128] {
    let mut di = [0u32; 128];
    let mut count = 0usize;
    for chunk in data.chunks_exact(4) {
        di[count] = u32::from_be_bytes(chunk.try_into().expect("4 bytes"));
        count += 1;
    }
    let mut di0 = di[0];
    for i in 0..112 {
        let di1 = di[i + 1];
        let di14 = di[i + 14];
        let r1 = rol32(di1, 14) ^ rol32(di1, 25) ^ (di1 >> 3);
        let r2 = rol32(di14, 13) ^ rol32(di14, 15) ^ (di14 >> 10);
        di[i + 16] = di0
            .wrapping_add(di[i + 9])
            .wrapping_add(r1)
            .wrapping_add(r2);
        di0 = di1;
    }
    di
}

fn mix_rounds(
    mut state: Vec<u32>,
    rounds: &[u32; 11],
    di: &[u32; 128],
    tt: &[u32],
    iv_v1: u32,
) -> Vec<u32> {
    for i in 0..rounds[0] {
        let base = iv_v1.wrapping_add(i);
        let w = di[(base & 127) as usize];
        let n1 = (((state[rounds[3] as usize] ^ state[rounds[4] as usize])
            & state[rounds[1] as usize])
            ^ state[rounds[3] as usize])
            & MASK32;
        let n2 = rol32(state[rounds[1] as usize], 26)
            ^ rol32(state[rounds[1] as usize], 21)
            ^ rol32(state[rounds[1] as usize], 7);
        let n4 = w
            .wrapping_add(n1)
            .wrapping_add(n2)
            .wrapping_add(tt[(base & 63) as usize])
            .wrapping_add(state[rounds[5] as usize]);
        let n5 = rol32(state[rounds[2] as usize], 30)
            ^ rol32(state[rounds[2] as usize], 19)
            ^ rol32(state[rounds[2] as usize], 10);
        let n6 = (state[rounds[2] as usize] & state[rounds[6] as usize])
            | ((state[rounds[2] as usize] | state[rounds[6] as usize])
                & state[rounds[7] as usize]);
        let n7 = n5.wrapping_add(n6);
        let old = state[rounds[9] as usize];
        state.rotate_right(1);
        state[rounds[10] as usize] = n7.wrapping_add(n4);
        state[rounds[8] as usize] = old.wrapping_add(n4);
    }
    state
}

fn branch0_f13(
    query_sm3: [u8; 32],
    body_md5: [u8; 16],
    ts: [u8; 4],
    khronos: u32,
    iv_v0: u32,
) -> Vec<u8> {
    let iv_v1 = BRANCH0_IV[(iv_v0 as usize).min(BRANCH0_IV.len() - 1)];
    let count_v1 = iv_v1.wrapping_add(khronos).wrapping_add(1) & 255;
    let count_v2 = iv_v1.wrapping_add(khronos);
    let tt: Vec<u32> = BRANCH0_TT.iter().map(|v| ror32(*v, count_v1)).collect();
    let n0 = (count_v2.wrapping_add(2)) & 7;
    let seed = [0xFAu8, 0x45, 0x61, 0xD7];
    let pad: Vec<u8> = seed
        .iter()
        .map(|s| ((*s as u32 | ((*s as u32) << 8)) >> n0) as u8)
        .collect();
    let mut data = Vec::new();
    data.extend_from_slice(&query_sm3);
    data.extend_from_slice(&body_md5);
    data.extend_from_slice(&ts);
    data.extend_from_slice(&pad);
    data.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 0xA0]);

    let di = expand_words(&data);
    let init: Vec<u32> = BRANCH0_INIT
        .iter()
        .map(|v| ror32(*v, count_v2 & 31))
        .collect();
    let d = mix_rounds(init.clone(), &BRANCH0_ROUNDS[iv_v0 as usize], &di, &tt, iv_v1);
    let mut ret = vec![0u8; 32];
    for i in 0..8 {
        ret[i * 4..i * 4 + 4].copy_from_slice(&(d[i].wrapping_add(init[i])).to_be_bytes());
    }
    for i in 0..16 {
        ret[i] ^= ret[16 + i];
    }
    let mut out = ret[..16].to_vec();
    out.extend_from_slice(&le32(sum_md5(&ret[..16])));
    out
}

fn md5_v3_step(
    kind: u8,
    a: u32,
    b: u32,
    c: u32,
    d: u32,
    m: u32,
    shift: u32,
    constant: u32,
) -> u32 {
    let f = match kind {
        0 => (b & c) | ((!b) & d),
        1 => (b & d) | (c & !d),
        2 => b ^ c ^ d,
        _ => c ^ (b | !d),
    };
    b.wrapping_add(rol32(
        a.wrapping_add(f).wrapping_add(m).wrapping_add(constant),
        shift,
    ))
}

fn md5_run(
    kind: u8,
    shifts: [u32; 16],
    offset: usize,
    a: &mut u32,
    b: &mut u32,
    c: &mut u32,
    d: &mut u32,
    m: &[u32; 16],
    sv: &[u32; 64],
    orders: &[u8],
) {
    for i in 0..16 {
        let w = m[orders[offset + i] as usize];
        let k = sv[offset + i];
        match i & 3 {
            0 => *a = md5_v3_step(kind, *a, *b, *c, *d, w, shifts[i], k),
            1 => *d = md5_v3_step(kind, *d, *a, *b, *c, w, shifts[i], k),
            2 => *c = md5_v3_step(kind, *c, *d, *a, *b, w, shifts[i], k),
            _ => *b = md5_v3_step(kind, *b, *c, *d, *a, w, shifts[i], k),
        }
    }
}

fn md5_sum_v3(message: &[u8], count_v2: u32, orders: &[u8], count_v1: u32) -> Vec<u8> {
    let sv: [u32; 64] = BRANCH2_SV
        .iter()
        .map(|v| ror32(*v, count_v1))
        .collect::<Vec<_>>()
        .try_into()
        .expect("64 values");
    let start = [
        ror32(0x79E0_F2FB, count_v2),
        ror32(0xC8B5_2570, count_v2),
        ror32(0xEBC2_F8CD, count_v2),
        ror32(0x7C10_4D93, count_v2),
    ];
    let end_count = (count_v2 + 6) & 255;
    let end = [
        ror32(0x19BE_4866, end_count),
        ror32(0xE859_86B4, end_count),
        ror32(0xE19B_326E, end_count),
        ror32(0x71D1_D7D4, end_count),
    ];
    let mut m = [0u32; 16];
    for i in 0..16 {
        m[i] = u32::from_le_bytes(message[i * 4..i * 4 + 4].try_into().expect("4 bytes"));
    }
    let (mut a, mut b, mut c, mut d) = (start[0], start[1], start[2], start[3]);
    md5_run(0, [7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22], 0, &mut a, &mut b, &mut c, &mut d, &m, &sv, orders);
    md5_run(1, [5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20], 16, &mut a, &mut b, &mut c, &mut d, &m, &sv, orders);
    md5_run(2, [4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23], 32, &mut a, &mut b, &mut c, &mut d, &m, &sv, orders);
    md5_run(3, [6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21], 48, &mut a, &mut b, &mut c, &mut d, &m, &sv, orders);
    let mut words = Vec::new();
    words.extend_from_slice(&le32(start[0].wrapping_add(a) ^ end[0]));
    words.extend_from_slice(&le32(start[1].wrapping_add(b) ^ end[1]));
    words.extend_from_slice(&le32(start[2].wrapping_add(c) ^ end[2]));
    words.extend_from_slice(&le32(start[3].wrapping_add(d) ^ end[3]));
    words.extend_from_slice(&le32(sum_md5(&words)));
    words
}

fn branch2_f13(
    iv: u32,
    query_sm3: [u8; 32],
    body_md5: [u8; 16],
    ts: [u8; 4],
    khronos: u32,
) -> Vec<u8> {
    let v = (iv & 13) * 86;
    let iv_v0 = (((v >> 15) & 255) + ((v >> 8) & 255)) & MASK32;
    let n1s: [u32; 5] = [
        0x8980_F29B, 0xEB54_9C7F, 0xB087_26DB, 0xD40C_B5E6, 0xE8F5_59E4,
    ];
    let n1 = n1s[(iv_v0 as usize).min(n1s.len() - 1)];
    let count_v1 = n1.wrapping_add(khronos).wrapping_add(1) & 255;
    let count_v2 = n1.wrapping_add(khronos);
    let shift = (count_v2.wrapping_add(5)) & 7;
    let seed = [0x84u8, 0x96, 0x77, 0x9D, 0xD4, 0x15, 0x0B, 0xF8];
    let pad: Vec<u8> = seed
        .iter()
        .map(|s| ((*s as u32 | ((*s as u32) << 8)) >> shift) as u8)
        .collect();
    let mut data = Vec::new();
    data.extend_from_slice(&query_sm3);
    data.extend_from_slice(&body_md5);
    data.extend_from_slice(&ts);
    data.extend_from_slice(&pad);
    data.extend_from_slice(&[0xA0, 0x01, 0x00, 0x00]);
    let begin = (iv_v0 as usize) << 6;
    let orders = &hex::decode(BRANCH2_ORDERS_HEX).expect("orders")[begin..begin + 64];
    md5_sum_v3(&data, count_v2, orders, count_v1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vector_pairs() -> Vec<(String, String)> {
        vec![
            ("iid".into(), "7350000000000000002".into()),
            ("device_id".into(), "7350000000000000001".into()),
            ("ac".into(), "wifi".into()),
            ("channel".into(), "xiaomi_1967_64".into()),
            ("aid".into(), "1967".into()),
            ("app_name".into(), "novelapp".into()),
            ("cdid".into(), "0f0e0d0c-0b0a-4908-8706-050403020100".into()),
            ("version_code".into(), "61732".into()),
            ("version_name".into(), "6.1.7.32".into()),
            ("device_platform".into(), "android".into()),
            ("os".into(), "android".into()),
            ("ssmix".into(), "a".into()),
            ("device_type".into(), "23127PN0CC".into()),
            ("device_brand".into(), "Xiaomi".into()),
            ("language".into(), "zh".into()),
            ("os_api".into(), "34".into()),
            ("os_version".into(), "14".into()),
            ("manifest_version_code".into(), "61732".into()),
            ("resolution".into(), "1200*2670".into()),
            ("dpi".into(), "460".into()),
            ("update_version_code".into(), "61732".into()),
            ("host_abi".into(), "arm64-v8a".into()),
            ("dragon_device_type".into(), "phone".into()),
            ("pv_player".into(), "61732".into()),
            ("compliance_status".into(), "0".into()),
            ("need_personal_recommend".into(), "1".into()),
            ("player_so_load".into(), "1".into()),
            ("is_android_pad_screen".into(), "0".into()),
            ("openudid".into(), "0123456789abcdef".into()),
            ("book_id".into(), "7682836637625093182".into()),
            ("item_ids".into(), "1234567890123456789".into()),
        ]
    }

    fn fixed_entropy() -> Entropy {
        Entropy {
            env_launch: 105,
            env_pid: 12345,
            now_secs: 1_766_400_000,
            message_random: 123_456_789,
            random: 234_567_890,
            packed_random: 345_678_901,
            gorgon_random: 456_789_012,
            helios_random: 567_890_123,
        }
    }

    #[test]
    fn signed_request_debug_redacts_query_and_header_values() {
        let signed = SignedRequest {
            query: "device_id=secret-device&token=secret-token".to_string(),
            ticket: 42,
            headers: BTreeMap::from([(
                "Cookie".to_string(),
                "secret-cookie".to_string(),
            )]),
        };
        let debug = format!("{signed:?}");
        assert!(!debug.contains("secret-device"));
        assert!(!debug.contains("secret-token"));
        assert!(!debug.contains("secret-cookie"));
        assert!(debug.contains("[redacted]"));
        assert!(debug.contains("Cookie"));
    }

    #[test]
    fn matches_6_1_7_get_batch_vector() {
        let signed = sign_request(
            "/reading/reader/batch_full/v",
            &vector_pairs(),
            1_766_400_000_123,
            "7350000000000000001",
            "6.1.7.32",
            None,
            Some(fixed_entropy()),
        );
        assert_eq!(signed.query, "iid=7350000000000000002&device_id=7350000000000000001&ac=wifi&channel=xiaomi_1967_64&aid=1967&app_name=novelapp&cdid=0f0e0d0c-0b0a-4908-8706-050403020100&version_code=61732&version_name=6.1.7.32&device_platform=android&os=android&ssmix=a&device_type=23127PN0CC&device_brand=Xiaomi&language=zh&os_api=34&os_version=14&manifest_version_code=61732&resolution=1200*2670&dpi=460&update_version_code=61732&host_abi=arm64-v8a&dragon_device_type=phone&pv_player=61732&compliance_status=0&need_personal_recommend=1&player_so_load=1&is_android_pad_screen=0&openudid=0123456789abcdef&book_id=7682836637625093182&item_ids=1234567890123456789&ts=1766400000&_rticket=1766400000123");
        assert_eq!(
            signed.headers.get("x-gorgon").map(String::as_str),
            Some("8404140c4001729b1d653f6aeb27e9c9c9cbca4d2a7d50a0cb1e")
        );
        assert_eq!(
            signed.headers.get("x-helios").map(String::as_str),
            Some("y1DZIYY4+NQ2EL9afP+ocwMquNxDZel+jzx3L4gBuPUXwX6b")
        );
        assert_eq!(
            signed.headers.get("x-ladon").map(String::as_str),
            Some("aUkgAA==")
        );
        assert_eq!(
            signed.headers.get("x-argus").map(String::as_str),
            Some("ACBJaQ==")
        );
        assert_eq!(
            signed.headers.get("x-medusa").map(String::as_str),
            Some(concat!(
                "AyBJaffIFpPX95VS1gqBGVfvKHHSOAABIxU1pIoUA8mIGIC6KJOzKWJadVNOx5BlA2rjQRWFyvYN38KdziGilrww",
                "JtVJG4XWP/IiwifoB3hKoNa9WFJrLDs1cYmafBLhNsQgBC6xifzCjWVqw0674W8iMnfisNuWv687E+2dncRCeFQNSzY",
                "fepRnFurDmDARtOA3Wr4QUNFYa0jiUWWZZh5dm6Lrfo5I6dk+GbFpnOck4nD8bEt8v6qO0P3cjQWdCPxmCyH/sDIi",
                "+ekrR1gCKc1Q8HPTUWwle/iW/g6VkNaPR3ovNINhIrUT+SrwWqhqvNSPVx+e//uBIeGLsz1zJPrIlW/jrE1v9v+Cqc",
                "ltdsyQ4+GK55qGi+oUkzJ2cR26rJkHI8swE9UTb/Q3YsN8ujiWb2vHVUucNYOyYn3jDatZWjQeWf+fiYlFHH2Mm/DdAK",
                "7XIopsQ3TaI6KhjOSAeQXu4eBdMWU5gPEWHih/j6sL95+4Tq52Ceu+/++6pOdRqCUQfAl4Iyna+O4nK+vVZopNISITt1",
                "91vJcdDvlZQjtdBLEefEYKohGBUpyd+ocjR8M+tZVWupU2aMgYtd0ik7Opj3uX9dvwrXhIipjVbXB7ut/VIgobHwaotX",
                "6tAf4VvAGFdV4uP8rMtWzm2KPy44sN2WTRM7/NMQ7T0X7VJevmnqDSLVaQ16CKVnHmYegBZkWM9k3uXclpmokh5dLvs9",
                "oIQg0rC9LnxjEHYH9urMHW9rv/lMYCpL/4bQudNDMBiEUW/4Z63oCbsWICSpLj/m2c3aLyz5lKpi6Otn+Lp1EVvoDld8",
                "4Bs5hDlszo+8wZ1TGwFHJcKdu82g12Pln/AjKxbYqZlq5JZMfeFcT9AJG9TgVatwfM2/t6Bo/Ypw4Q84Kc417Ujdndh6",
                "P9gluspVlnunej/LG27+vsMaeSQ2AleUdsO6J0o0mNFlRG6DiQLpOSisnumsn5O4ximWo+lVFnl69T6Yyb/m0l9YMb783K",
                "gv/4Jw7/+CZO+w0="
            ))
        );
    }

    #[test]
    fn branch_search_and_entropy_are_deterministic() {
        let a = sign_request(
            "/reading/reader/full/v",
            &vector_pairs()[..29],
            1_766_400_005_555,
            "7350000000000000001",
            "6.1.7.32",
            None,
            Some(fixed_entropy()),
        );
        let b = sign_request(
            "/reading/reader/full/v",
            &vector_pairs()[..29],
            1_766_400_005_555,
            "7350000000000000001",
            "6.1.7.32",
            None,
            Some(fixed_entropy()),
        );
        assert_eq!(a.query, b.query);
        assert_eq!(a.headers, b.headers);
    }
}
