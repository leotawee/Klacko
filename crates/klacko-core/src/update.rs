//! Update package verification: Ed25519 signature check against the release key, and
//! dotted-version comparison.

use ed25519_dalek::{Signature, VerifyingKey};

pub const UPDATE_KEY: [u8; 32] = [
    0x05, 0xb2, 0x6c, 0xed, 0xe9, 0x38, 0x36, 0x3f, 0x81, 0x96, 0xa7, 0xb9, 0xcc, 0x5c, 0x7d, 0x55,
    0xc8, 0xf5, 0xad, 0x97, 0xc7, 0x7e, 0xcf, 0x3e, 0x17, 0xcc, 0x28, 0x0e, 0x08, 0x82, 0x22, 0xaf,
];

/// Parses `major.minor.patch`. Each part is non-empty ASCII digits that fit in `u16`.
pub fn parse(s: &str) -> Option<[u16; 3]> {
    let mut parts = s.split('.');
    let mut out = [0u16; 3];
    for slot in &mut out {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = p.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// True when both versions parse and `candidate` is strictly greater than `current`.
pub fn newer(candidate: &str, current: &str) -> bool {
    matches!((parse(candidate), parse(current)), (Some(c), Some(k)) if c > k)
}

/// True when `signature` is a valid strict Ed25519 signature of `data` under [`UPDATE_KEY`].
pub fn signed(data: &[u8], signature: &[u8]) -> bool {
    signed_with(&UPDATE_KEY, data, signature)
}

/// True when `signature` is a valid strict Ed25519 signature of `data` under `key`.
pub fn signed_with(key: &[u8; 32], data: &[u8], signature: &[u8]) -> bool {
    let Ok(sig) = Signature::from_slice(signature) else {
        return false;
    };
    VerifyingKey::from_bytes(key).is_ok_and(|key| key.verify_strict(data, &sig).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_compares_numerically() {
        assert!(newer("0.1.11", "0.1.10"));
        assert!(newer("0.2.0", "0.1.99"));
        assert!(newer("1.0.0", "0.9.9"));
        assert!(!newer("0.1.10", "0.1.10"));
        assert!(!newer("0.1.9", "0.1.10"));
        assert!(!newer("garbage", "0.1.10"));
    }

    #[test]
    fn parse_rejects_malformed_versions() {
        for bad in [
            "",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "v1.2.3",
            "1.2.3/..",
            "1.2.-3",
            "1..3",
            "1.2.99999",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        assert_eq!(parse("1.2.3"), Some([1, 2, 3]));
    }

    #[test]
    fn signed_rejects_zero_signatures() {
        assert!(!signed(b"package", &[0u8; 64]));
        assert!(!signed(b"package", &[0u8; 63]));
    }
}
