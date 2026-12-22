//! The secrets: pairing codes, drawn from the operating system's randomness and kept as their HMAC
//! under the app key, and device tokens, kept as their SHA-256.

use hmac::{Hmac, KeyInit, Mac};
use laravel::crypt::Encrypter;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// Crockford's base 32: no I, L, O or U, so a code read off a screen isn't typed as another.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Characters in a code: 40 bits.
const CODE_LENGTH: usize = 8;

/// A new code, each character as likely.
pub(crate) fn random_code() -> laravel::Result<String> {
    let mut bytes = [0; CODE_LENGTH];
    getrandom::fill(&mut bytes)?;
    // 256 is a multiple of 32, so the low five bits favour no character...
    Ok(bytes
        .iter()
        .map(|byte| char::from(ALPHABET[usize::from(byte & 31)]))
        .collect())
}

/// `code` as it was typed, in capitals, without spaces and dashes, and with Crockford's
/// look-alikes read as the digits they look like (O as 0, I and L as 1). `None` when that isn't a
/// code.
pub(crate) fn typed(code: &str) -> Option<String> {
    let code: String = code
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    (code.len() == CODE_LENGTH && code.bytes().all(|byte| ALPHABET.contains(&byte))).then_some(code)
}

/// The code as a person reads it: `K7QF-M2XD`.
pub(crate) fn shown(code: &str) -> String {
    format!("{}-{}", &code[..4], &code[4..])
}

/// The HMAC-SHA256 of `code` under the app key, then under each of `APP_PREVIOUS_KEYS`, in hex.
/// The first is what's stored; the others find a code made just before a key rotation. A plain
/// hash wouldn't do, as every 40-bit code hashes in minutes.
pub(crate) fn digests(code: &str) -> laravel::Result<Vec<String>> {
    let encrypter = Encrypter::from_config(&laravel::config().app)?;
    Ok(encrypter
        .keys()
        .map(|key| {
            let mut mac =
                Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes a key of any length");
            mac.update(b"laravel-device-pairing:");
            mac.update(code.as_bytes());
            hex::encode(mac.finalize().into_bytes())
        })
        .collect())
}

/// A new device token's secret: `prefix`, as `DEVICE_PAIRING_TOKEN_PREFIX` gives it, then 40
/// letters and digits, about 238 bits.
pub(crate) fn random_token(prefix: &str) -> String {
    format!("{prefix}{}", laravel::str::random(40))
}

/// The SHA-256 of a token's secret, in hex: what's stored. It isn't keyed, so rotating `APP_KEY`
/// signs no device out, and the secret is too long to guess from it.
pub(crate) fn token_hash(secret: &str) -> String {
    hex::encode(Sha256::digest(secret.as_bytes()))
}

/// Whether two hashes are the same, taking as long wherever they differ.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_eight_of_crockfords_characters_and_typed_loosely() {
        let code = random_code().unwrap();
        assert_eq!(code.len(), 8);
        assert_eq!(typed(&code).as_deref(), Some(code.as_str()));
        assert_eq!(shown("K7QFM2XD"), "K7QF-M2XD");

        assert_eq!(typed("k7qf-m2xd").as_deref(), Some("K7QFM2XD"));
        assert_eq!(typed(" K7QF M2XD ").as_deref(), Some("K7QFM2XD"));
        assert_eq!(typed("OIL0-1234").as_deref(), Some("01101234"));
        assert_eq!(typed("K7QF-M2X"), None, "too short");
        assert_eq!(typed("K7QF-M2XDD"), None, "too long");
        assert_eq!(typed("K7QF-M2XU"), None, "U isn't Crockford's");
        assert_eq!(typed("K7QF-M2X%"), None);
    }

    #[test]
    fn hashes_compare_whole() {
        let hash = token_hash("secret");
        assert_eq!(hash.len(), 64);
        assert!(same(&hash, &token_hash("secret")));
        assert!(!same(&hash, &token_hash("secreT")));
        assert!(!same(&hash, &hash[..63]));
    }
}
