use base64::{engine::general_purpose::STANDARD, Engine as _};
use md5::Md5;
use sha1::{Digest as _, Sha1};

fn hex_upper(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub(crate) fn pre_hash(content: &[u8]) -> String {
    let prefix = &content[..content.len().min(1024)];
    hex_upper(&Sha1::digest(prefix))
}

pub(crate) fn content_hash(content: &[u8]) -> String {
    hex_upper(&Sha1::digest(content))
}

pub(crate) fn proof_code(access_token: &str, content: &[u8]) -> String {
    if content.is_empty() {
        return String::new();
    }
    let digest = Md5::digest(access_token.as_bytes());
    let mut first_8 = [0u8; 8];
    first_8.copy_from_slice(&digest[..8]);
    let num = u64::from_be_bytes(first_8);
    let start = (num % (content.len() as u64)) as usize;
    let end = start.saturating_add(8).min(content.len());
    STANDARD.encode(&content[start..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pre_hash_uses_first_kib() {
        let two_kib = pre_hash(&[b'a'; 2048]);
        let one_kib = pre_hash(&[b'a'; 1024]);
        assert_eq!(two_kib, one_kib);
        assert_eq!(one_kib.len(), 40);
        assert!(one_kib
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F')));
        assert_eq!(one_kib, content_hash(&[b'a'; 1024]));
    }

    #[test]
    fn content_hash_matches_known_sha1() {
        assert_eq!(
            content_hash(b""),
            "DA39A3EE5E6B4B0D3255BFEF95601890AFD80709"
        );
        assert_eq!(
            content_hash(b"abc"),
            "A9993E364706816ABA3E25717850C26C9CD0D89D"
        );
    }

    #[test]
    fn proof_code_matches_reference_vector() {
        // md5("token-fixture") = 4343e6d67e7521a3cebafaa95ba5523b
        // 0x4343e6d67e7521a3 % 16 = 3 -> b"0123456789abcdef"[3..11] = b"3456789a"
        // base64("3456789a") = "MzQ1Njc4OWE="
        assert_eq!(
            proof_code("token-fixture", b"0123456789abcdef"),
            "MzQ1Njc4OWE="
        );
    }

    #[test]
    fn proof_code_handles_empty_and_short_content() {
        assert_eq!(proof_code("t", b""), "");

        let short = proof_code("t", b"abc");
        assert!(short.len() <= 4);
        let decoded = STANDARD
            .decode(&short)
            .expect("proof_code should produce valid standard base64");
        assert!(!decoded.is_empty() && decoded.len() <= 3);
    }
}
