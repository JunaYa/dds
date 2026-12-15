use base64::{engine::general_purpose::STANDARD, Engine};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use ring::{
    aead, hkdf, hmac, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    num::NonZeroU32,
};
use tauri::Runtime;

use crate::{Cloud, SecretSlot};

pub(crate) const MAGIC: &[u8; 4] = b"LDAY";
pub(crate) const FORMAT_VERSION: u8 = 2;
pub(crate) const ALG_AES_256_GCM: u8 = 1;
pub(crate) const FLAG_GZIP: u8 = 1;
pub(crate) const PBKDF2_ITERATIONS: u32 = 600_000;
pub(crate) const MIN_PASSPHRASE_LEN: usize = 8;
pub(crate) const MAX_PASSPHRASE_LEN: usize = 256;
pub(crate) const VAULT_MANIFEST_NAME: &str = "manifest.ldmeta";

const VAULT_FORMAT: &str = "little-days-vault";
const VAULT_KDF: &str = "pbkdf2-hmac-sha256";
const VAULT_CHECK_SENTINEL: &[u8] = b"little-days-vault-v2";
const MIN_PBKDF2_ITERATIONS: u32 = 100_000;
const MAX_PBKDF2_ITERATIONS: u32 = 2_000_000;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const HEADER_LEN: usize = 4 + 1 + 1 + 1 + 1 + 16 + NONCE_LEN; // 36 bytes
const RECOVERY_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum ObjectKind {
    Checkpoint = 1,
    Op = 2,
    Meta = 3,
    Blob = 4,
    Backup = 5,
}

impl ObjectKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Checkpoint => "checkpoint",
            Self::Op => "op",
            Self::Meta => "meta",
            Self::Blob => "blob",
            Self::Backup => "backup",
        }
    }

    pub(crate) fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Checkpoint),
            2 => Some(Self::Op),
            3 => Some(Self::Meta),
            4 => Some(Self::Blob),
            5 => Some(Self::Backup),
            _ => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct VaultManifest {
    pub(crate) format: String,
    pub(crate) version: u8,
    pub(crate) kdf: String,
    pub(crate) iterations: u32,
    pub(crate) salt: String,
    pub(crate) key_id: String,
    pub(crate) wrapped_dek: String,
    pub(crate) check: String,
}

#[derive(Clone)]
pub(crate) struct VaultKey {
    key_id: [u8; 16],
    dek: [u8; 32],
}

impl VaultKey {
    pub(crate) fn key_id_hex(&self) -> String {
        hex_encode(&self.key_id)
    }

    #[cfg(test)]
    pub(crate) fn from_raw(key_id: [u8; 16], dek: [u8; 32]) -> Self {
        Self { key_id, dek }
    }

    pub(crate) fn to_stored(&self, provider: &str, account: &str) -> StoredVaultKey {
        StoredVaultKey {
            provider: provider.to_owned(),
            account: account.to_owned(),
            key_id: self.key_id_hex(),
            dek_b64: STANDARD.encode(self.dek),
        }
    }

    pub(crate) fn from_stored(stored: &StoredVaultKey) -> Result<Self, String> {
        let key_id = hex_decode_16(&stored.key_id).ok_or("Invalid stored vault key")?;
        let dek_bytes = STANDARD
            .decode(stored.dek_b64.as_bytes())
            .map_err(|_| "Invalid stored vault key")?;
        let dek: [u8; 32] = dek_bytes
            .try_into()
            .map_err(|_| "Invalid stored vault key")?;
        Ok(Self { key_id, dek })
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoredVaultKey {
    pub(crate) provider: String,
    pub(crate) account: String,
    pub(crate) key_id: String,
    pub(crate) dek_b64: String,
}

struct HkdfLen(usize);

impl hkdf::KeyType for HkdfLen {
    fn len(&self) -> usize {
        self.0
    }
}

fn fill_random(dest: &mut [u8]) -> Result<(), String> {
    SystemRandom::new()
        .fill(dest)
        .map_err(|_| "System random generator is unavailable".to_owned())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_nibble_lower(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn hex_decode_16(text: &str) -> Option<[u8; 16]> {
    let raw = text.as_bytes();
    if raw.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (index, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble_lower(raw[index * 2])?;
        let lo = hex_nibble_lower(raw[index * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

fn hkdf_derive_32(dek: &[u8; 32], info: &[u8]) -> [u8; 32] {
    let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, &[]);
    let prk = salt.extract(dek);
    let info_slices = [info];
    let okm = prk
        .expand(&info_slices, HkdfLen(32))
        .expect("HKDF-SHA256 32-byte expand cannot fail");
    let mut out = [0u8; 32];
    okm.fill(&mut out)
        .expect("HKDF-SHA256 32-byte fill cannot fail");
    out
}

fn aes_gcm_seal_with_nonce(
    key_bytes: &[u8; 32],
    nonce: [u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let unbound = aead::UnboundKey::new(&aead::AES_256_GCM, key_bytes)
        .map_err(|_| "Encryption initialization failed".to_owned())?;
    let key = aead::LessSafeKey::new(unbound);
    let mut in_out = Vec::with_capacity(plaintext.len() + TAG_LEN);
    in_out.extend_from_slice(plaintext);
    key.seal_in_place_append_tag(
        aead::Nonce::assume_unique_for_key(nonce),
        aead::Aad::from(aad),
        &mut in_out,
    )
    .map_err(|_| "Encryption failed".to_owned())?;
    Ok(in_out)
}

fn aes_gcm_open(
    key_bytes: &[u8; 32],
    nonce: [u8; NONCE_LEN],
    aad: &[u8],
    ciphertext_and_tag: &[u8],
) -> Result<Vec<u8>, ()> {
    let unbound = aead::UnboundKey::new(&aead::AES_256_GCM, key_bytes).map_err(|_| ())?;
    let key = aead::LessSafeKey::new(unbound);
    let mut in_out = ciphertext_and_tag.to_vec();
    let plaintext = key
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(aad),
            &mut in_out,
        )
        .map_err(|_| ())?;
    let len = plaintext.len();
    in_out.truncate(len);
    Ok(in_out)
}

fn validate_new_passphrase(passphrase: &str) -> Result<(), String> {
    if passphrase.trim().is_empty() {
        return Err("Sync passphrase cannot be empty".to_owned());
    }
    if passphrase.chars().count() < MIN_PASSPHRASE_LEN {
        return Err(format!(
            "Sync passphrase must be at least {MIN_PASSPHRASE_LEN} characters"
        ));
    }
    if passphrase.len() > MAX_PASSPHRASE_LEN {
        return Err(format!(
            "Sync passphrase must be at most {MAX_PASSPHRASE_LEN} bytes"
        ));
    }
    Ok(())
}

pub(crate) fn generate_recovery_code() -> Result<String, String> {
    let mut bytes = [0u8; 12];
    fill_random(&mut bytes)?;

    let mut symbols = Vec::with_capacity(20);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for byte in bytes {
        acc = (acc << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = ((acc >> bits) & 0x1f) as usize;
            symbols.push(RECOVERY_ALPHABET[idx] as char);
        }
    }
    if bits > 0 {
        let idx = ((acc << (5 - bits)) & 0x1f) as usize;
        symbols.push(RECOVERY_ALPHABET[idx] as char);
    }

    let mut formatted = String::with_capacity(24);
    for (index, ch) in symbols.into_iter().enumerate() {
        if index > 0 && index % 4 == 0 {
            formatted.push('-');
        }
        formatted.push(ch);
    }
    Ok(formatted)
}

fn create_manifest_with_iterations(
    passphrase: &str,
    account: &str,
    iterations: u32,
) -> Result<(VaultManifest, VaultKey), String> {
    validate_new_passphrase(passphrase)?;
    let iter_nz = NonZeroU32::new(iterations).ok_or("Invalid KDF iterations")?;

    let mut salt = [0u8; 16];
    let mut key_id = [0u8; 16];
    let mut dek = [0u8; 32];
    let mut wrap_nonce = [0u8; NONCE_LEN];
    let mut check_nonce = [0u8; NONCE_LEN];
    fill_random(&mut salt)?;
    fill_random(&mut key_id)?;
    fill_random(&mut dek)?;
    fill_random(&mut wrap_nonce)?;
    fill_random(&mut check_nonce)?;

    let mut kek = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iter_nz,
        &salt,
        passphrase.as_bytes(),
        &mut kek,
    );

    let key_id_hex = hex_encode(&key_id);
    let wrap_aad = format!("LDAY:v2:wrap:{account}:{key_id_hex}");
    let wrapped_ct = aes_gcm_seal_with_nonce(&kek, wrap_nonce, wrap_aad.as_bytes(), &dek)?;
    let mut wrapped_dek = Vec::with_capacity(NONCE_LEN + wrapped_ct.len());
    wrapped_dek.extend_from_slice(&wrap_nonce);
    wrapped_dek.extend_from_slice(&wrapped_ct);

    let check_aad = format!("LDAY:v2:check:{account}:{key_id_hex}");
    let check_ct =
        aes_gcm_seal_with_nonce(&dek, check_nonce, check_aad.as_bytes(), VAULT_CHECK_SENTINEL)?;
    let mut check = Vec::with_capacity(NONCE_LEN + check_ct.len());
    check.extend_from_slice(&check_nonce);
    check.extend_from_slice(&check_ct);

    let manifest = VaultManifest {
        format: VAULT_FORMAT.to_owned(),
        version: FORMAT_VERSION,
        kdf: VAULT_KDF.to_owned(),
        iterations,
        salt: STANDARD.encode(salt),
        key_id: key_id_hex,
        wrapped_dek: STANDARD.encode(wrapped_dek),
        check: STANDARD.encode(check),
    };
    Ok((manifest, VaultKey { key_id, dek }))
}

pub(crate) fn create_manifest(
    passphrase: &str,
    account: &str,
) -> Result<(VaultManifest, VaultKey), String> {
    create_manifest_with_iterations(passphrase, account, PBKDF2_ITERATIONS)
}

pub(crate) fn unlock_manifest(
    manifest: &VaultManifest,
    passphrase: &str,
    account: &str,
) -> Result<VaultKey, String> {
    if manifest.format != VAULT_FORMAT
        || manifest.version != FORMAT_VERSION
        || manifest.kdf != VAULT_KDF
    {
        return Err("Unsupported vault manifest".to_owned());
    }
    if !(MIN_PBKDF2_ITERATIONS..=MAX_PBKDF2_ITERATIONS).contains(&manifest.iterations) {
        return Err("Invalid vault manifest".to_owned());
    }
    let iter_nz = NonZeroU32::new(manifest.iterations).ok_or("Invalid vault manifest")?;

    let salt = STANDARD
        .decode(manifest.salt.as_bytes())
        .map_err(|_| "Invalid vault manifest")?;
    if salt.len() != 16 {
        return Err("Invalid vault manifest".to_owned());
    }
    let key_id = hex_decode_16(&manifest.key_id).ok_or("Invalid vault manifest")?;

    let wrapped_dek = STANDARD
        .decode(manifest.wrapped_dek.as_bytes())
        .map_err(|_| "Invalid vault manifest")?;
    if wrapped_dek.len() != NONCE_LEN + 32 + TAG_LEN {
        return Err("Invalid vault manifest".to_owned());
    }

    let check = STANDARD
        .decode(manifest.check.as_bytes())
        .map_err(|_| "Invalid vault manifest")?;
    if check.len() < NONCE_LEN + TAG_LEN {
        return Err("Invalid vault manifest".to_owned());
    }

    if passphrase.len() > MAX_PASSPHRASE_LEN {
        return Err("Incorrect sync passphrase".to_owned());
    }

    let mut kek = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iter_nz,
        &salt,
        passphrase.as_bytes(),
        &mut kek,
    );

    let wrap_nonce: [u8; NONCE_LEN] = wrapped_dek[..NONCE_LEN]
        .try_into()
        .map_err(|_| "Invalid vault manifest")?;
    let wrap_aad = format!("LDAY:v2:wrap:{account}:{}", manifest.key_id);
    let dek_vec = aes_gcm_open(&kek, wrap_nonce, wrap_aad.as_bytes(), &wrapped_dek[NONCE_LEN..])
        .map_err(|_| "Incorrect sync passphrase".to_owned())?;
    let dek: [u8; 32] = dek_vec
        .try_into()
        .map_err(|_| "Incorrect sync passphrase".to_owned())?;

    let check_nonce: [u8; NONCE_LEN] = check[..NONCE_LEN]
        .try_into()
        .map_err(|_| "Invalid vault manifest")?;
    let check_aad = format!("LDAY:v2:check:{account}:{}", manifest.key_id);
    let sentinel = aes_gcm_open(&dek, check_nonce, check_aad.as_bytes(), &check[NONCE_LEN..])
        .map_err(|_| "Incorrect sync passphrase".to_owned())?;
    if sentinel.as_slice() != VAULT_CHECK_SENTINEL {
        return Err("Incorrect sync passphrase".to_owned());
    }

    Ok(VaultKey { key_id, dek })
}

pub(crate) fn hmac_object_id(key: &VaultKey, purpose: &str, input: &[u8]) -> String {
    let k_name = hkdf_derive_32(&key.dek, b"little-days:v2:name");
    let hmac_key = hmac::Key::new(hmac::HMAC_SHA256, &k_name);
    let mut ctx = hmac::Context::with_key(&hmac_key);
    ctx.update(purpose.as_bytes());
    ctx.update(b":");
    ctx.update(input);
    let tag = ctx.sign();
    hex_encode(&tag.as_ref()[..16])
}

fn kind_subkey(key: &VaultKey, kind: ObjectKind) -> [u8; 32] {
    let info = format!("little-days:v2:kind:{}", kind.as_str());
    hkdf_derive_32(&key.dek, info.as_bytes())
}

pub(crate) fn seal_payload(
    key: &VaultKey,
    kind: ObjectKind,
    account: &str,
    logical_id: &str,
    plaintext: &[u8],
    compress: bool,
) -> Result<Vec<u8>, String> {
    let flags = if compress { FLAG_GZIP } else { 0 };
    let payload = if compress {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(plaintext)
            .map_err(|_| "Failed to compress cloud payload".to_owned())?;
        encoder
            .finish()
            .map_err(|_| "Failed to compress cloud payload".to_owned())?
    } else {
        plaintext.to_vec()
    };

    let subkey = kind_subkey(key, kind);
    let mut nonce = [0u8; NONCE_LEN];
    fill_random(&mut nonce)?;

    let aad = format!("LDAY:v2:{}:{}:{}:{}", kind.as_str(), flags, account, logical_id);
    let ciphertext = aes_gcm_seal_with_nonce(&subkey, nonce, aad.as_bytes(), &payload)?;

    let mut envelope = Vec::with_capacity(HEADER_LEN + ciphertext.len());
    envelope.extend_from_slice(MAGIC);
    envelope.push(FORMAT_VERSION);
    envelope.push(ALG_AES_256_GCM);
    envelope.push(kind as u8);
    envelope.push(flags);
    envelope.extend_from_slice(&key.key_id);
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&ciphertext);
    Ok(envelope)
}

pub(crate) fn open_payload(
    key: &VaultKey,
    expected_kind: ObjectKind,
    account: &str,
    logical_id: &str,
    envelope: &[u8],
    max_plaintext_bytes: usize,
) -> Result<Vec<u8>, String> {
    if envelope.len() < HEADER_LEN + TAG_LEN {
        return Err("Invalid encrypted cloud file".to_owned());
    }
    if &envelope[0..4] != MAGIC
        || envelope[4] != FORMAT_VERSION
        || envelope[5] != ALG_AES_256_GCM
    {
        return Err("Unsupported encrypted cloud file".to_owned());
    }
    let kind = ObjectKind::from_u8(envelope[6]).ok_or("Invalid encrypted cloud file")?;
    if kind != expected_kind {
        return Err("Unexpected encrypted cloud file kind".to_owned());
    }
    let flags = envelope[7];
    if flags & !FLAG_GZIP != 0 {
        return Err("Unsupported encrypted cloud file flags".to_owned());
    }
    if envelope[8..24] != key.key_id {
        return Err("Encrypted cloud file belongs to a different vault key".to_owned());
    }

    let nonce: [u8; NONCE_LEN] = envelope[24..HEADER_LEN]
        .try_into()
        .map_err(|_| "Invalid encrypted cloud file")?;
    let subkey = kind_subkey(key, expected_kind);
    let aad = format!(
        "LDAY:v2:{}:{}:{}:{}",
        expected_kind.as_str(),
        flags,
        account,
        logical_id
    );
    let decrypted = aes_gcm_open(&subkey, nonce, aad.as_bytes(), &envelope[HEADER_LEN..])
        .map_err(|_| "Failed to decrypt cloud file".to_owned())?;

    if flags & FLAG_GZIP != 0 {
        let limit = (max_plaintext_bytes as u64).saturating_add(1);
        let mut decoder = GzDecoder::new(decrypted.as_slice()).take(limit);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|_| "Corrupted encrypted cloud file".to_owned())?;
        if out.len() > max_plaintext_bytes {
            return Err("Cloud file is too large".to_owned());
        }
        Ok(out)
    } else {
        if decrypted.len() > max_plaintext_bytes {
            return Err("Cloud file is too large".to_owned());
        }
        Ok(decrypted)
    }
}

impl<R: Runtime> Cloud<R> {
    pub(crate) fn load_vault_key(
        &self,
        provider: &str,
        account: &str,
    ) -> Result<Option<VaultKey>, String> {
        let Some(raw) = self.secret(SecretSlot::VaultKey)? else {
            return Ok(None);
        };
        let Ok(stored) = serde_json::from_str::<StoredVaultKey>(&raw) else {
            return Ok(None);
        };
        if stored.provider != provider || stored.account != account {
            return Ok(None);
        }
        Ok(VaultKey::from_stored(&stored).ok())
    }

    pub(crate) fn save_vault_key(
        &self,
        provider: &str,
        account: &str,
        key: Option<&VaultKey>,
    ) -> Result<(), String> {
        let encoded = match key {
            Some(key) => Some(
                serde_json::to_string(&key.to_stored(provider, account))
                    .map_err(|_| "Could not encode vault key".to_owned())?,
            ),
            None => None,
        };
        self.save_secret(SecretSlot::VaultKey, encoded)
    }

    pub(crate) fn clear_vault_key_for_provider(&self, provider: &str) -> Result<(), String> {
        let Some(raw) = self.secret(SecretSlot::VaultKey)? else {
            return Ok(());
        };
        match serde_json::from_str::<StoredVaultKey>(&raw) {
            Ok(stored) if stored.provider == provider => {
                self.save_vault_key(provider, &stored.account, None)
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const FAST_TEST_ITERATIONS: u32 = MIN_PBKDF2_ITERATIONS;

    fn test_key(seed: u8) -> VaultKey {
        VaultKey::from_raw([seed; 16], [seed.wrapping_add(1); 32])
    }

    #[test]
    fn manifest_create_and_unlock_roundtrip() {
        // Verify production default iterations (600_000) end-to-end.
        let (manifest, created_key) =
            create_manifest("correct-horse-battery-staple", "acct-123").unwrap();
        assert_eq!(manifest.format, "little-days-vault");
        assert_eq!(manifest.version, 2);
        assert_eq!(manifest.kdf, "pbkdf2-hmac-sha256");
        assert_eq!(manifest.iterations, PBKDF2_ITERATIONS);
        assert_eq!(manifest.key_id.len(), 32);
        assert_eq!(manifest.key_id, created_key.key_id_hex());

        let unlocked =
            unlock_manifest(&manifest, "correct-horse-battery-staple", "acct-123").unwrap();
        assert_eq!(unlocked.key_id, created_key.key_id);
        assert_eq!(unlocked.dek, created_key.dek);

        // Verify StoredVaultKey serialization roundtrip.
        let stored = unlocked.to_stored("alipan", "acct-123");
        let restored = VaultKey::from_stored(&stored).unwrap();
        assert_eq!(restored.key_id, unlocked.key_id);
        assert_eq!(restored.dek, unlocked.dek);

        // Use MIN_PBKDF2_ITERATIONS for negative-case checks to keep tests crisp.
        let (fast_manifest, _) =
            create_manifest_with_iterations("my-secret-passphrase", "acct-123", FAST_TEST_ITERATIONS)
                .unwrap();

        // Wrong passphrase -> generic message without leaking internals.
        let err = unlock_manifest(&fast_manifest, "wrong-passphrase", "acct-123")
            .err()
            .unwrap();
        assert_eq!(err, "Incorrect sync passphrase");

        // Wrong account -> AAD mismatch -> same generic message.
        let err = unlock_manifest(&fast_manifest, "my-secret-passphrase", "acct-other")
            .err()
            .unwrap();
        assert_eq!(err, "Incorrect sync passphrase");

        // Tampered wrapped_dek -> fails unwrap cleanly.
        let mut tampered = fast_manifest.clone();
        let mut raw_wrapped = STANDARD.decode(&tampered.wrapped_dek).unwrap();
        raw_wrapped[20] ^= 0x01;
        tampered.wrapped_dek = STANDARD.encode(raw_wrapped);
        let err = unlock_manifest(&tampered, "my-secret-passphrase", "acct-123")
            .err()
            .unwrap();
        assert_eq!(err, "Incorrect sync passphrase");

        // Tampered check sentinel -> rejected.
        let mut tampered_check = fast_manifest.clone();
        let mut raw_check = STANDARD.decode(&tampered_check.check).unwrap();
        raw_check[15] ^= 0x80;
        tampered_check.check = STANDARD.encode(raw_check);
        let err = unlock_manifest(&tampered_check, "my-secret-passphrase", "acct-123")
            .err()
            .unwrap();
        assert_eq!(err, "Incorrect sync passphrase");

        // Low iterations rejected by production unlock_manifest.
        let (low_iter_manifest, _) =
            create_manifest_with_iterations("my-secret-passphrase", "acct-123", 10_000).unwrap();
        assert!(unlock_manifest(&low_iter_manifest, "my-secret-passphrase", "acct-123").is_err());

        let mut below_min = fast_manifest.clone();
        below_min.iterations = MIN_PBKDF2_ITERATIONS - 1;
        assert!(unlock_manifest(&below_min, "my-secret-passphrase", "acct-123").is_err());

        // Passphrase bounds in create_manifest.
        assert!(create_manifest("short", "acct-123").is_err());
        assert!(create_manifest("        ", "acct-123").is_err());
        assert!(create_manifest(&"a".repeat(MAX_PASSPHRASE_LEN + 1), "acct-123").is_err());
    }

    #[test]
    fn seal_and_open_roundtrip_compressed_and_raw() {
        let key = test_key(7);
        let plaintext = b"{\"version\":2,\"entries\":[{\"id\":\"1\",\"note\":\"hello world\"}]}";

        for kind in [
            ObjectKind::Checkpoint,
            ObjectKind::Op,
            ObjectKind::Meta,
            ObjectKind::Blob,
            ObjectKind::Backup,
        ] {
            for compress in [false, true] {
                let envelope = seal_payload(
                    &key,
                    kind,
                    "acct-1",
                    "logical-id-42",
                    plaintext,
                    compress,
                )
                .unwrap();
                assert_eq!(&envelope[0..4], MAGIC);
                assert_eq!(envelope[4], FORMAT_VERSION);
                assert_eq!(envelope[5], ALG_AES_256_GCM);
                assert_eq!(envelope[6], kind as u8);
                assert_eq!(envelope[7], if compress { FLAG_GZIP } else { 0 });

                let opened = open_payload(
                    &key,
                    kind,
                    "acct-1",
                    "logical-id-42",
                    &envelope,
                    1024 * 1024,
                )
                .unwrap();
                assert_eq!(opened, plaintext);
            }
        }
    }

    #[test]
    fn open_rejects_tampered_ciphertext_and_swapped_aad() {
        let key = test_key(11);
        let other_key = test_key(22);
        let plaintext = b"sensitive diary entry";
        let envelope = seal_payload(
            &key,
            ObjectKind::Op,
            "acct-a",
            "op-001",
            plaintext,
            true,
        )
        .unwrap();

        // Swapped kind
        assert!(open_payload(&key, ObjectKind::Checkpoint, "acct-a", "op-001", &envelope, 4096).is_err());

        // Swapped account
        assert!(open_payload(&key, ObjectKind::Op, "acct-b", "op-001", &envelope, 4096).is_err());

        // Swapped logical_id
        assert!(open_payload(&key, ObjectKind::Op, "acct-a", "op-002", &envelope, 4096).is_err());

        // Wrong key
        assert!(open_payload(&other_key, ObjectKind::Op, "acct-a", "op-001", &envelope, 4096).is_err());

        // Flip 1 byte in ciphertext
        let mut flipped_ct = envelope.clone();
        let last = flipped_ct.len() - 1;
        flipped_ct[last] ^= 0x01;
        assert!(open_payload(&key, ObjectKind::Op, "acct-a", "op-001", &flipped_ct, 4096).is_err());

        // Flip 1 byte in nonce
        let mut flipped_nonce = envelope.clone();
        flipped_nonce[HEADER_LEN - 1] ^= 0x01;
        assert!(open_payload(&key, ObjectKind::Op, "acct-a", "op-001", &flipped_nonce, 4096).is_err());

        // Flip flags header byte (mismatch with AAD)
        let mut flipped_flags = envelope.clone();
        flipped_flags[7] ^= FLAG_GZIP;
        assert!(open_payload(&key, ObjectKind::Op, "acct-a", "op-001", &flipped_flags, 4096).is_err());
    }

    #[test]
    fn open_rejects_decompression_bomb() {
        let key = test_key(33);
        let bomb_plaintext = vec![0u8; 2 * 1024 * 1024];
        let envelope = seal_payload(
            &key,
            ObjectKind::Checkpoint,
            "acct-1",
            "ckpt-bomb",
            &bomb_plaintext,
            true,
        )
        .unwrap();
        // Compressed envelope of 2 MiB zeros is tiny (~2 KiB), well under 64 KiB.
        assert!(envelope.len() < 16 * 1024);

        let err = open_payload(
            &key,
            ObjectKind::Checkpoint,
            "acct-1",
            "ckpt-bomb",
            &envelope,
            64 * 1024,
        )
        .err()
        .unwrap();
        assert_eq!(err, "Cloud file is too large");
    }

    #[test]
    fn hmac_object_id_is_deterministic_and_key_scoped() {
        let key_a = test_key(1);
        let key_b = test_key(2);

        let id1 = hmac_object_id(&key_a, "op", b"entry-123");
        let id2 = hmac_object_id(&key_a, "op", b"entry-123");
        assert_eq!(id1, id2);
        assert_eq!(id1.len(), 32);
        assert!(id1
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));

        let different_purpose = hmac_object_id(&key_a, "blob", b"entry-123");
        assert_ne!(id1, different_purpose);

        let different_input = hmac_object_id(&key_a, "op", b"entry-124");
        assert_ne!(id1, different_input);

        let different_key = hmac_object_id(&key_b, "op", b"entry-123");
        assert_ne!(id1, different_key);
    }

    #[test]
    fn recovery_code_has_expected_format_and_entropy() {
        let mut seen = HashSet::new();
        for _ in 0..32 {
            let code = generate_recovery_code().unwrap();
            assert_eq!(code.len(), 24);
            let groups: Vec<&str> = code.split('-').collect();
            assert_eq!(groups.len(), 5);
            for group in groups {
                assert_eq!(group.len(), 4);
                for byte in group.bytes() {
                    assert!(
                        RECOVERY_ALPHABET.contains(&byte),
                        "unexpected char in recovery code"
                    );
                    assert!(!matches!(byte, b'I' | b'L' | b'O' | b'U'));
                }
            }
            assert!(validate_new_passphrase(&code).is_ok());
            assert!(seen.insert(code));
        }
    }
}
