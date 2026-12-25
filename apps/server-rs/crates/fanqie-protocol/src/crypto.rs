//! Pure cryptographic primitives used by the Fanqie protocol.
//!
//! The signature/registration layout is ported from the Apache-2.0
//! `ohbit/fanqie-dl` implementation (see the crate's `THIRD_PARTY_NOTICES.md`).
//! This module only exposes algorithms and never logs keys or plaintext.

use std::io::Read;

use aes::{Aes128, Aes192, Aes256};
use base64::Engine;
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use flate2::read::GzDecoder;
use md5::{Digest as Md5Digest, Md5};
use sha2::Sha512;
use sm3::Sm3;

use crate::ProtocolError;

const TT_CONST_HEX: &str = concat!(
    "4dd4c2e6b83162090e52b3c7a6733ba41cb2462b829ab58a196b39db57177524",
    "f49baf7f08e8d68d26a72e37c1a95a2f1f05a51892aef2949732b62a38aadd58"
);
const TT_PREFIX_HEX: &str = "3176c9b6d71579d7e82179c9e7cbde787b54d541bad3b15f2e8fed92293fa25a";
const TT_MAGIC: [u8; 6] = [0x74, 0x63, 0x05, 0x10, 0x00, 0x00];

/// MD5 digest.
pub fn md5(data: &[u8]) -> [u8; 16] {
    let mut hasher = Md5::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// Lowercase hex MD5.
pub fn md5_hex(data: &[u8]) -> String {
    hex::encode(md5(data))
}

/// Uppercase hex MD5 (used by `x-ss-stub`).
pub fn md5_hex_upper(data: &[u8]) -> String {
    hex::encode_upper(md5(data))
}

/// SM3 digest.
pub fn sm3(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sm3::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// SHA-512 digest.
pub fn sha512(data: &[u8]) -> [u8; 64] {
    let mut hasher = Sha512::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// PKCS#7 padding, using a 16-byte block size.
pub fn pkcs7_pad(data: &[u8]) -> Vec<u8> {
    let pad = 16 - (data.len() % 16);
    let mut out = Vec::with_capacity(data.len() + pad);
    out.extend_from_slice(data);
    out.extend(std::iter::repeat(pad as u8).take(pad));
    out
}

/// PKCS#7 unpadding for a 16-byte block size.
pub fn pkcs7_unpad(data: &[u8]) -> Result<Vec<u8>, ProtocolError> {
    let Some(&pad) = data.last() else {
        return Err(ProtocolError::KeyInvalid);
    };
    let pad = pad as usize;
    if pad == 0 || pad > 16 || pad > data.len() {
        return Err(ProtocolError::KeyInvalid);
    }
    if !data[data.len() - pad..].iter().all(|b| *b == pad as u8) {
        return Err(ProtocolError::KeyInvalid);
    }
    Ok(data[..data.len() - pad].to_vec())
}

/// AES-CBC encryption with PKCS#7 padding.
pub fn aes_cbc_encrypt(
    plain: &[u8],
    key: &[u8],
    iv: &[u8],
) -> Result<Vec<u8>, ProtocolError> {
    if iv.len() != 16 {
        return Err(ProtocolError::InvalidInput("AES IV must be 16 bytes".into()));
    }
    match key.len() {
        16 => Ok(cbc::Encryptor::<Aes128>::new_from_slices(key, iv)
            .map_err(|_| ProtocolError::KeyInvalid)?
            .encrypt_padded_vec_mut::<Pkcs7>(plain)),
        24 => Ok(cbc::Encryptor::<Aes192>::new_from_slices(key, iv)
            .map_err(|_| ProtocolError::KeyInvalid)?
            .encrypt_padded_vec_mut::<Pkcs7>(plain)),
        32 => Ok(cbc::Encryptor::<Aes256>::new_from_slices(key, iv)
            .map_err(|_| ProtocolError::KeyInvalid)?
            .encrypt_padded_vec_mut::<Pkcs7>(plain)),
        _ => Err(ProtocolError::KeyInvalid),
    }
}

/// AES-CBC decryption with strict PKCS#7 unpadding.
pub fn aes_cbc_decrypt(
    ciphertext: &[u8],
    key: &[u8],
    iv: &[u8],
) -> Result<Vec<u8>, ProtocolError> {
    if iv.len() != 16 || ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
        return Err(ProtocolError::KeyInvalid);
    }
    let plain = match key.len() {
        16 => cbc::Decryptor::<Aes128>::new_from_slices(key, iv)
            .map_err(|_| ProtocolError::KeyInvalid)?
            .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
            .map_err(|_| ProtocolError::KeyInvalid)?,
        24 => cbc::Decryptor::<Aes192>::new_from_slices(key, iv)
            .map_err(|_| ProtocolError::KeyInvalid)?
            .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
            .map_err(|_| ProtocolError::KeyInvalid)?,
        32 => cbc::Decryptor::<Aes256>::new_from_slices(key, iv)
            .map_err(|_| ProtocolError::KeyInvalid)?
            .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
            .map_err(|_| ProtocolError::KeyInvalid)?,
        _ => return Err(ProtocolError::KeyInvalid),
    };
    Ok(plain)
}

/// Decrypt one chapter payload: `base64(iv || AES-CBC(ciphertext))`.
///
/// The upstream sometimes marks a payload as compressed but leaves it as plain
/// UTF-8; in that case a failed gzip attempt is intentionally ignored.
pub fn decrypt_chapter(
    content_b64: &str,
    key_hex: &str,
    compress_status: i64,
) -> Result<String, ProtocolError> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(content_b64.trim())
        .map_err(|_| ProtocolError::KeyInvalid)?;
    if raw.len() <= 16 || (raw.len() - 16) % 16 != 0 {
        return Err(ProtocolError::KeyInvalid);
    }
    let key = hex::decode(key_hex.trim()).map_err(|_| ProtocolError::KeyInvalid)?;
    let mut plain = aes_cbc_decrypt(&raw[16..], &key, &raw[..16])?;
    if compress_status == 1 || plain.starts_with(&[0x1f, 0x8b]) {
        if let Ok(unpacked) = gunzip_limited(&plain, 16 * 1024 * 1024) {
            plain = unpacked;
        }
    }
    String::from_utf8(plain).map_err(|_| ProtocolError::Upstream("chapter is not UTF-8".into()))
}

/// Device-registration envelope: `MAGIC(6) || PREFIX(32) || AES-128-CBC(SHA512(data) || data)`.
pub fn tt_encrypt(data: &[u8]) -> Vec<u8> {
    let prefix = hex::decode(TT_PREFIX_HEX).expect("TT prefix is valid hex");
    let constant = hex::decode(TT_CONST_HEX).expect("TT constant is valid hex");
    let prefix_hash = sha512(&prefix);
    let mut material = Vec::with_capacity(64 + constant.len());
    material.extend_from_slice(&prefix_hash);
    material.extend_from_slice(&constant);
    let key_iv = sha512(&material);
    let key = &key_iv[..16];
    let iv = &key_iv[16..32];
    let mut plain = Vec::with_capacity(64 + data.len());
    plain.extend_from_slice(&sha512(data));
    plain.extend_from_slice(data);

    let encrypted = aes_cbc_encrypt(&plain, key, iv).expect("static TT key is valid");
    let mut out = Vec::with_capacity(TT_MAGIC.len() + prefix.len() + encrypted.len());
    out.extend_from_slice(&TT_MAGIC);
    out.extend_from_slice(&prefix);
    out.extend_from_slice(&encrypted);
    out
}

/// Limit gunzip output to `limit` bytes.
pub fn gunzip_limited(data: &[u8], limit: usize) -> Result<Vec<u8>, ProtocolError> {
    let mut decoder = GzDecoder::new(data);
    let mut out = Vec::new();
    let mut limited = decoder.by_ref().take((limit as u64) + 1);
    limited
        .read_to_end(&mut out)
        .map_err(|e| ProtocolError::Upstream(format!("gzip decode failed: {e}")))?;
    if out.len() > limit {
        return Err(ProtocolError::Upstream(
            "gzip output exceeds the configured limit".into(),
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sm3_known_vector() {
        assert_eq!(
            hex::encode(sm3(b"abc")),
            "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"
        );
    }

    #[test]
    fn md5_known_vector() {
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn aes_cbc_round_trip_and_padding_reject() {
        let key = [7u8; 16];
        let iv = [9u8; 16];
        let ciphertext = aes_cbc_encrypt("番茄小说".as_bytes(), &key, &iv).unwrap();
        assert_eq!(
            aes_cbc_decrypt(&ciphertext, &key, &iv).unwrap(),
            "番茄小说".as_bytes()
        );
        assert!(pkcs7_unpad(&[1, 2, 3]).is_err());
        assert!(aes_cbc_decrypt(&ciphertext[..15], &key, &iv).is_err());
    }

    #[test]
    fn tt_encrypt_fixed_vector() {
        let encrypted = tt_encrypt(br#"{"magic_tag":"ss_app_log"}"#);
        assert_eq!(
            hex::encode(encrypted),
            concat!(
                "7463051000003176c9b6d71579d7e82179c9e7cbde787b54d541bad3b15f2e8fed92293fa25a",
                "ba0ea9756267d09ad8538f9fdd6cecd537e139d67c8571acfa87dfe7b60b636849f5a5a70e63e3",
                "12860c7e7ca1dd6e0ec64b0995128a7a0de36800fcb4c42ad66bb794e1298d008535be295f80e",
                "5b03b8f33a1f1bb9d7402b9251815270a0d6c"
            )
        );
    }

    #[test]
    fn gunzip_limit_is_enforced() {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        use std::io::Write;
        encoder.write_all(&vec![b'a'; 2048]).unwrap();
        let compressed = encoder.finish().unwrap();
        assert_eq!(gunzip_limited(&compressed, 4096).unwrap().len(), 2048);
        assert!(gunzip_limited(&compressed, 1024).is_err());
    }
}
