use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use crate::vault::{self, ObjectKind, VaultKey};

pub(crate) const BLOB_PREFIX: &str = "ldblob://";
pub(crate) const MAX_BLOB_BYTES: usize = 10 * 1024 * 1024;
pub(crate) const CHECKPOINT_OP_THRESHOLD: usize = 30;

const MAX_STATE_BYTES: usize = 20 * 1024 * 1024;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const JPEG_DATA_PREFIX: &str = "data:image/jpeg;base64,";
const PNG_DATA_PREFIX: &str = "data:image/png;base64,";
const VALID_COLLECTIONS: [&str; 4] = ["children", "types", "records", "supplies"];
const META_COLLECTIONS: [&str; 3] = ["children", "types", "supplies"];
const LOCAL_LAST_PUSHED_ID: &str = "local-last-pushed";

#[derive(Clone)]
pub(crate) struct ExtractedBlob {
    pub(crate) blob_id: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) ext: String,
    pub(crate) raw_bytes: Vec<u8>,
}

fn is_valid_hex_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn parse_blob_ref(value: &str) -> Option<(&str, &str)> {
    let rest = value.strip_prefix(BLOB_PREFIX)?;
    let (ext, blob_id) = rest.split_once('/')?;
    if !matches!(ext, "jpg" | "png") {
        return None;
    }
    if !is_valid_hex_id(blob_id) {
        return None;
    }
    Some((ext, blob_id))
}

pub(crate) fn extract_blobs(
    state: &mut Value,
    key: &VaultKey,
) -> Result<Vec<ExtractedBlob>, String> {
    let entries = state
        .get_mut("entries")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "Invalid sync data".to_owned())?;

    let mut seen = HashSet::new();
    let mut extracted = Vec::new();

    for entry in entries.iter_mut() {
        let Some(versions) = entry.get_mut("versions").and_then(Value::as_array_mut) else {
            continue;
        };
        for version in versions.iter_mut() {
            let Some(photos) = version
                .get_mut("value")
                .and_then(Value::as_object_mut)
                .and_then(|obj| obj.get_mut("photos"))
                .and_then(Value::as_array_mut)
            else {
                continue;
            };
            for photo in photos.iter_mut() {
                let Some(raw_str) = photo.as_str() else {
                    continue;
                };
                let (ext, b64) = if let Some(rest) = raw_str.strip_prefix(JPEG_DATA_PREFIX) {
                    ("jpg", rest)
                } else if let Some(rest) = raw_str.strip_prefix(PNG_DATA_PREFIX) {
                    ("png", rest)
                } else {
                    continue;
                };

                let raw_bytes = STANDARD
                    .decode(b64.as_bytes())
                    .map_err(|_| "Invalid photo attachment".to_owned())?;
                if raw_bytes.is_empty() {
                    return Err("Invalid photo attachment".to_owned());
                }
                if raw_bytes.len() > MAX_BLOB_BYTES {
                    return Err("Photo attachment is too large".to_owned());
                }

                let plain_sha256 = Sha256::digest(&raw_bytes);
                let blob_id = vault::hmac_object_id(key, "blob", plain_sha256.as_slice());
                *photo = Value::String(format!("{BLOB_PREFIX}{ext}/{blob_id}"));

                if seen.insert(blob_id.clone()) {
                    extracted.push(ExtractedBlob {
                        blob_id,
                        ext: ext.to_owned(),
                        raw_bytes,
                    });
                }
            }
        }
    }

    Ok(extracted)
}

pub(crate) fn collect_blob_refs(state: &Value) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    let mut refs = Vec::new();

    let Some(entries) = state.get("entries").and_then(Value::as_array) else {
        return refs;
    };

    for entry in entries {
        let Some(versions) = entry.get("versions").and_then(Value::as_array) else {
            continue;
        };
        for version in versions {
            let Some(photos) = version
                .get("value")
                .and_then(Value::as_object)
                .and_then(|obj| obj.get("photos"))
                .and_then(Value::as_array)
            else {
                continue;
            };
            for photo in photos {
                let Some(raw_str) = photo.as_str() else {
                    continue;
                };
                if let Some((ext, blob_id)) = parse_blob_ref(raw_str) {
                    let pair = (ext.to_owned(), blob_id.to_owned());
                    if seen.insert(pair.clone()) {
                        refs.push(pair);
                    }
                }
            }
        }
    }

    refs
}

pub(crate) fn hydrate_blobs(
    state: &mut Value,
    resolver: &HashMap<String, Vec<u8>>,
) -> Result<(), String> {
    let entries = state
        .get_mut("entries")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "Invalid sync data".to_owned())?;

    for entry in entries.iter_mut() {
        let Some(versions) = entry.get_mut("versions").and_then(Value::as_array_mut) else {
            continue;
        };
        for version in versions.iter_mut() {
            let Some(photos) = version
                .get_mut("value")
                .and_then(Value::as_object_mut)
                .and_then(|obj| obj.get_mut("photos"))
                .and_then(Value::as_array_mut)
            else {
                continue;
            };
            for photo in photos.iter_mut() {
                let Some(raw_str) = photo.as_str() else {
                    continue;
                };
                if !raw_str.starts_with(BLOB_PREFIX) {
                    continue;
                }
                let Some((ext, blob_id)) = parse_blob_ref(raw_str) else {
                    return Err("Invalid cloud photo reference".to_owned());
                };
                let Some(raw_bytes) = resolver.get(blob_id) else {
                    return Err("Missing cloud photo attachment".to_owned());
                };
                if raw_bytes.is_empty() {
                    return Err("Invalid cloud photo attachment".to_owned());
                }
                if raw_bytes.len() > MAX_BLOB_BYTES {
                    return Err("Photo attachment is too large".to_owned());
                }
                let prefix = match ext {
                    "jpg" => JPEG_DATA_PREFIX,
                    "png" => PNG_DATA_PREFIX,
                    _ => return Err("Invalid cloud photo reference".to_owned()),
                };
                let encoded = STANDARD.encode(raw_bytes);
                *photo = Value::String(format!("{prefix}{encoded}"));
            }
        }
    }

    Ok(())
}

fn write_canonical_json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(num) => out.push_str(&num.to_string()),
        Value::String(_) => {
            out.push_str(&serde_json::to_string(value).expect("string serialization cannot fail"));
        }
        Value::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_canonical_json(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut pairs: Vec<(&str, &Value)> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            pairs.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
            out.push('{');
            for (idx, (k, v)) in pairs.into_iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).expect("key serialization cannot fail"));
                out.push(':');
                write_canonical_json(v, out);
            }
            out.push('}');
        }
    }
}

pub(crate) fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical_json(value, &mut out);
    out
}

fn parse_clock(value: &Value) -> Result<HashMap<String, u64>, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "Invalid sync data".to_owned())?;
    let mut clock = HashMap::with_capacity(obj.len());
    for (device, seq_val) in obj {
        if device.is_empty() {
            return Err("Invalid sync clock".to_owned());
        }
        let seq = seq_val
            .as_u64()
            .filter(|&n| n <= MAX_SAFE_INTEGER)
            .ok_or_else(|| "Invalid sync clock".to_owned())?;
        clock.insert(device.clone(), seq);
    }
    Ok(clock)
}

fn entry_key(entry: &Value) -> Result<(String, String), String> {
    let obj = entry
        .as_object()
        .ok_or_else(|| "Invalid sync data".to_owned())?;
    let collection = obj
        .get("collection")
        .and_then(Value::as_str)
        .filter(|c| VALID_COLLECTIONS.contains(c))
        .ok_or_else(|| "Invalid sync data".to_owned())?;
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Invalid sync data".to_owned())?;
    Ok((collection.to_owned(), id.to_owned()))
}

fn validate_state_envelope(state: &Value) -> Result<(&Value, &Vec<Value>), String> {
    let obj = state
        .as_object()
        .ok_or_else(|| "Invalid sync data".to_owned())?;
    if obj.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("Invalid sync data".to_owned());
    }
    let clock = obj
        .get("clock")
        .ok_or_else(|| "Invalid sync data".to_owned())?;
    let _ = parse_clock(clock)?;
    let entries = obj
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| "Invalid sync data".to_owned())?;
    Ok((clock, entries))
}

pub(crate) fn build_meta_shard(state: &Value) -> Result<Value, String> {
    let (clock, entries) = validate_state_envelope(state)?;
    let mut meta_entries: Vec<((String, String), Value)> = Vec::new();
    let mut seen = HashSet::new();

    for entry in entries {
        let key = entry_key(entry)?;
        if !seen.insert(key.clone()) {
            return Err("Duplicate sync entry".to_owned());
        }
        if META_COLLECTIONS.contains(&key.0.as_str()) {
            meta_entries.push((key, entry.clone()));
        }
    }

    meta_entries.sort_by(|(a, _), (b, _)| a.cmp(b));
    let sorted: Vec<Value> = meta_entries.into_iter().map(|(_, entry)| entry).collect();

    Ok(json!({
        "shard": "meta",
        "version": 1,
        "clock": clock,
        "entries": sorted,
    }))
}

pub(crate) fn compute_delta_op(
    prev: Option<&Value>,
    current: &Value,
) -> Result<Option<Value>, String> {
    let (current_clock, current_entries_raw) = validate_state_envelope(current)?;

    let mut current_entries: Vec<((String, String), &Value)> =
        Vec::with_capacity(current_entries_raw.len());
    let mut current_keys = HashSet::with_capacity(current_entries_raw.len());
    for entry in current_entries_raw {
        let key = entry_key(entry)?;
        if !current_keys.insert(key.clone()) {
            return Err("Duplicate sync entry".to_owned());
        }
        current_entries.push((key, entry));
    }
    current_entries.sort_by(|(a, _), (b, _)| a.cmp(b));

    let changed_entries: Vec<Value> = if let Some(prev_state) = prev {
        let (prev_clock, prev_entries_raw) = validate_state_envelope(prev_state)?;
        let mut prev_map: HashMap<(String, String), String> =
            HashMap::with_capacity(prev_entries_raw.len());
        for entry in prev_entries_raw {
            let key = entry_key(entry)?;
            if prev_map.insert(key, canonical_json(entry)).is_some() {
                return Err("Duplicate sync entry".to_owned());
            }
        }

        // Tombstones normally keep deleted entries present. If an entry vanished
        // completely from current, fall back to emitting all current entries.
        let has_vanished_entry = prev_map.keys().any(|k| !current_keys.contains(k));
        if has_vanished_entry {
            current_entries
                .into_iter()
                .map(|(_, entry)| entry.clone())
                .collect()
        } else {
            let mut changed = Vec::new();
            for (key, entry) in current_entries {
                let current_canon = canonical_json(entry);
                let is_same = prev_map
                    .get(&key)
                    .is_some_and(|prev_canon| prev_canon == &current_canon);
                if !is_same {
                    changed.push(entry.clone());
                }
            }
            if changed.is_empty() && canonical_json(prev_clock) == canonical_json(current_clock) {
                return Ok(None);
            }
            changed
        }
    } else {
        current_entries
            .into_iter()
            .map(|(_, entry)| entry.clone())
            .collect()
    };

    Ok(Some(json!({
        "shard": "op",
        "version": 1,
        "clock": current_clock,
        "entries": changed_entries,
    })))
}

#[derive(Clone)]
struct ParsedVersion {
    device: String,
    sequence: u64,
    value: Value,
    canonical_value: String,
}

impl ParsedVersion {
    fn version_key(&self) -> String {
        format!("{}:{}", self.device, self.sequence)
    }

    fn to_json(&self) -> Value {
        json!({
            "device": self.device,
            "sequence": self.sequence,
            "value": self.value,
        })
    }
}

struct ParsedSource {
    clock: HashMap<String, u64>,
    entries: HashMap<(String, String), Vec<ParsedVersion>>,
}

fn parse_source(value: &Value, expected_shard: Option<&str>) -> Result<ParsedSource, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "Invalid sync data".to_owned())?;
    if obj.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("Invalid sync data".to_owned());
    }
    match expected_shard {
        Some(expected) => {
            if obj.get("shard").and_then(Value::as_str) != Some(expected) {
                return Err("Invalid sync shard".to_owned());
            }
        }
        None => {
            if let Some(tag) = obj.get("shard").and_then(Value::as_str) {
                if tag != "checkpoint" {
                    return Err("Invalid sync checkpoint".to_owned());
                }
            }
        }
    }

    let clock = parse_clock(
        obj.get("clock")
            .ok_or_else(|| "Invalid sync data".to_owned())?,
    )?;
    let entries_raw = obj
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| "Invalid sync data".to_owned())?;

    let mut entries: HashMap<(String, String), Vec<ParsedVersion>> =
        HashMap::with_capacity(entries_raw.len());

    for entry in entries_raw {
        let key = entry_key(entry)?;
        if entries.contains_key(&key) {
            return Err("Duplicate sync entry".to_owned());
        }
        let versions_raw = entry
            .get("versions")
            .and_then(Value::as_array)
            .filter(|vs| !vs.is_empty())
            .ok_or_else(|| "Invalid sync data".to_owned())?;

        let mut seen_dots = HashSet::with_capacity(versions_raw.len());
        let mut versions = Vec::with_capacity(versions_raw.len());

        for version in versions_raw {
            let v_obj = version
                .as_object()
                .ok_or_else(|| "Invalid sync data".to_owned())?;
            let device = v_obj
                .get("device")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Invalid sync data".to_owned())?;
            let sequence = v_obj
                .get("sequence")
                .and_then(Value::as_u64)
                .filter(|&n| n >= 1 && n <= MAX_SAFE_INTEGER)
                .ok_or_else(|| "Invalid sync clock".to_owned())?;
            let val = v_obj
                .get("value")
                .ok_or_else(|| "Invalid sync data".to_owned())?;

            if clock.get(device).copied().unwrap_or(0) < sequence
                || !seen_dots.insert((device.to_owned(), sequence))
            {
                return Err("Invalid sync clock".to_owned());
            }

            versions.push(ParsedVersion {
                device: device.to_owned(),
                sequence,
                canonical_value: canonical_json(val),
                value: val.clone(),
            });
        }

        entries.insert(key, versions);
    }

    Ok(ParsedSource { clock, entries })
}

pub(crate) fn reassemble_state(
    checkpoints: &[Value],
    meta_shards: &[Value],
    op_shards: &[Value],
) -> Result<Option<Value>, String> {
    if checkpoints.is_empty() && meta_shards.is_empty() && op_shards.is_empty() {
        return Ok(None);
    }

    let mut parsed_checkpoints = Vec::with_capacity(checkpoints.len());
    for cp in checkpoints {
        parsed_checkpoints.push(parse_source(cp, None)?);
    }

    let mut parsed_partials = Vec::with_capacity(meta_shards.len() + op_shards.len());
    for meta in meta_shards {
        parsed_partials.push(parse_source(meta, Some("meta"))?);
    }
    for op in op_shards {
        parsed_partials.push(parse_source(op, Some("op"))?);
    }

    let mut global_clock: BTreeMap<String, u64> = BTreeMap::new();
    let mut all_keys: BTreeSet<(String, String)> = BTreeSet::new();
    let mut partial_by_key: HashMap<(String, String), Vec<usize>> = HashMap::new();

    for cp in &parsed_checkpoints {
        for (device, &seq) in &cp.clock {
            global_clock
                .entry(device.clone())
                .and_modify(|cur| *cur = (*cur).max(seq))
                .or_insert(seq);
        }
        for key in cp.entries.keys() {
            all_keys.insert(key.clone());
        }
    }

    for (idx, partial) in parsed_partials.iter().enumerate() {
        for (device, &seq) in &partial.clock {
            global_clock
                .entry(device.clone())
                .and_modify(|cur| *cur = (*cur).max(seq))
                .or_insert(seq);
        }
        for key in partial.entries.keys() {
            all_keys.insert(key.clone());
            partial_by_key.entry(key.clone()).or_default().push(idx);
        }
    }

    let mut merged_entries: Vec<Value> = Vec::with_capacity(all_keys.len());

    for key in all_keys {
        // Applicable assertions for this (collection, id):
        // - Every full checkpoint applies to ALL keys (empty versions if absent).
        // - Every partial shard applies ONLY to keys explicitly present in that shard.
        let mut assertions: Vec<(Option<&[ParsedVersion]>, &HashMap<String, u64>)> =
            Vec::with_capacity(
                parsed_checkpoints.len()
                    + partial_by_key.get(&key).map_or(0, Vec::len),
            );

        for cp in &parsed_checkpoints {
            assertions.push((cp.entries.get(&key).map(Vec::as_slice), &cp.clock));
        }
        if let Some(indices) = partial_by_key.get(&key) {
            for &idx in indices {
                let partial = &parsed_partials[idx];
                assertions.push((
                    partial.entries.get(&key).map(Vec::as_slice),
                    &partial.clock,
                ));
            }
        }

        // Gather all candidate dots and detect identity collisions.
        let mut candidates: HashMap<(&str, u64), &ParsedVersion> = HashMap::new();
        for &(maybe_versions, _) in &assertions {
            let Some(versions) = maybe_versions else {
                continue;
            };
            for version in versions {
                let dot = (version.device.as_str(), version.sequence);
                if let Some(existing) = candidates.get(&dot) {
                    if existing.canonical_value != version.canonical_value {
                        return Err("Sync identity collision".to_owned());
                    }
                } else {
                    candidates.insert(dot, version);
                }
            }
        }

        // A dot survives iff NO applicable assertion supersedes it.
        let mut surviving: Vec<&ParsedVersion> = Vec::new();
        for version in candidates.into_values() {
            let survives = assertions.iter().all(|&(maybe_versions, clock)| {
                let present = maybe_versions.is_some_and(|vs| {
                    vs.iter()
                        .any(|c| c.device == version.device && c.sequence == version.sequence)
                });
                present || clock.get(&version.device).copied().unwrap_or(0) < version.sequence
            });
            if survives {
                surviving.push(version);
            }
        }

        if !surviving.is_empty() {
            surviving.sort_by(|a, b| a.version_key().cmp(&b.version_key()));
            let versions_json: Vec<Value> = surviving.into_iter().map(ParsedVersion::to_json).collect();
            merged_entries.push(json!({
                "collection": key.0,
                "id": key.1,
                "versions": versions_json,
            }));
        }
    }

    let mut clock_map = Map::with_capacity(global_clock.len());
    for (device, seq) in global_clock {
        clock_map.insert(device, Value::from(seq));
    }

    Ok(Some(json!({
        "version": 1,
        "clock": Value::Object(clock_map),
        "entries": merged_entries,
    })))
}

fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "Invalid sync cache path".to_owned())?;
    fs::create_dir_all(parent).map_err(|_| "Could not create sync cache directory".to_owned())?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid sync cache path".to_owned())?;
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4()));
    if fs::write(&tmp_path, data).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Err("Could not write sync cache file".to_owned());
    }
    if fs::rename(&tmp_path, path).is_err() {
        #[cfg(windows)]
        {
            let _ = fs::remove_file(path);
            if fs::rename(&tmp_path, path).is_ok() {
                return Ok(());
            }
        }
        let _ = fs::remove_file(&tmp_path);
        return Err("Could not finalize sync cache file".to_owned());
    }
    Ok(())
}

pub(crate) struct LocalSyncCache {
    root: PathBuf,
}

impl LocalSyncCache {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn blob_path(&self, blob_id: &str) -> Option<PathBuf> {
        if !is_valid_hex_id(blob_id) {
            return None;
        }
        Some(self.root.join("blobs").join(format!("{blob_id}.bin")))
    }

    fn last_pushed_path(&self) -> PathBuf {
        self.root.join("last_pushed.ldbin")
    }

    pub(crate) fn read_blob(&self, key: &VaultKey, blob_id: &str) -> Option<Vec<u8>> {
        let path = self.blob_path(blob_id)?;
        let bytes = fs::read(path).ok()?;
        if bytes.is_empty() || bytes.len() > MAX_BLOB_BYTES {
            return None;
        }
        let digest = Sha256::digest(&bytes);
        if vault::hmac_object_id(key, "blob", digest.as_slice()) != blob_id {
            return None;
        }
        Some(bytes)
    }

    pub(crate) fn write_blob(&self, blob_id: &str, raw_bytes: &[u8]) -> Result<(), String> {
        let path = self
            .blob_path(blob_id)
            .ok_or_else(|| "Invalid cloud photo reference".to_owned())?;
        if raw_bytes.is_empty() {
            return Err("Invalid photo attachment".to_owned());
        }
        if raw_bytes.len() > MAX_BLOB_BYTES {
            return Err("Photo attachment is too large".to_owned());
        }
        atomic_write(&path, raw_bytes)
    }

    pub(crate) fn read_last_pushed(&self, key: &VaultKey, account: &str) -> Option<Value> {
        let bytes = fs::read(self.last_pushed_path()).ok()?;
        let plaintext = vault::open_payload(
            key,
            ObjectKind::Checkpoint,
            account,
            LOCAL_LAST_PUSHED_ID,
            &bytes,
            MAX_STATE_BYTES,
        )
        .ok()?;
        let value: Value = serde_json::from_slice(&plaintext).ok()?;
        validate_state_envelope(&value).ok()?;
        Some(value)
    }

    pub(crate) fn write_last_pushed(
        &self,
        key: &VaultKey,
        account: &str,
        state: &Value,
    ) -> Result<(), String> {
        validate_state_envelope(state)?;
        let plaintext =
            serde_json::to_vec(state).map_err(|_| "Could not encode sync state".to_owned())?;
        let sealed = vault::seal_payload(
            key,
            ObjectKind::Checkpoint,
            account,
            LOCAL_LAST_PUSHED_ID,
            &plaintext,
            true,
        )?;
        atomic_write(&self.last_pushed_path(), &sealed)
    }

    pub(crate) fn clear(&self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key(seed: u8) -> VaultKey {
        VaultKey::from_raw([seed; 16], [seed.wrapping_add(7); 32])
    }

    fn make_entry(collection: &str, id: &str, versions: Vec<Value>) -> Value {
        json!({
            "collection": collection,
            "id": id,
            "versions": versions,
        })
    }

    fn make_version(device: &str, sequence: u64, value: Value) -> Value {
        json!({
            "device": device,
            "sequence": sequence,
            "value": value,
        })
    }

    #[test]
    fn extracts_deduplicates_and_hydrates_photos() {
        let key = test_key(1);
        let jpg_bytes = b"\xff\xd8\xff\xe0fake-jpeg-payload".to_vec();
        let png_bytes = b"\x89PNG\r\n\x1a\nfake-png-payload".to_vec();
        let jpg_uri = format!("{JPEG_DATA_PREFIX}{}", STANDARD.encode(&jpg_bytes));
        let png_uri = format!("{PNG_DATA_PREFIX}{}", STANDARD.encode(&png_bytes));

        let original = json!({
            "version": 1,
            "clock": { "dev-a": 2 },
            "entries": [
                make_entry("records", "r1", vec![make_version("dev-a", 1, json!({
                    "id": "r1",
                    "photos": [jpg_uri, png_uri]
                }))]),
                make_entry("records", "r2", vec![make_version("dev-a", 2, json!({
                    "id": "r2",
                    "photos": [jpg_uri]
                }))]),
                make_entry("records", "r3", vec![make_version("dev-a", 2, Value::Null)])
            ]
        });

        let mut dehydrated = original.clone();
        let blobs = extract_blobs(&mut dehydrated, &key).unwrap();
        assert_eq!(blobs.len(), 2);
        assert_eq!(blobs[0].ext, "jpg");
        assert_eq!(blobs[0].raw_bytes, jpg_bytes);
        assert_eq!(blobs[1].ext, "png");
        assert_eq!(blobs[1].raw_bytes, png_bytes);

        let serialized = serde_json::to_string(&dehydrated).unwrap();
        assert!(!serialized.contains("data:image/"));

        let refs = collect_blob_refs(&dehydrated);
        assert_eq!(
            refs,
            vec![
                ("jpg".to_owned(), blobs[0].blob_id.clone()),
                ("png".to_owned(), blobs[1].blob_id.clone()),
            ]
        );
        assert_eq!(
            parse_blob_ref(&format!("ldblob://jpg/{}", blobs[0].blob_id)),
            Some(("jpg", blobs[0].blob_id.as_str()))
        );
        assert_eq!(parse_blob_ref("ldblob://gif/0123456789abcdef0123456789abcdef"), None);
        assert_eq!(parse_blob_ref("ldblob://jpg/0123456789ABCDEF0123456789ABCDEF"), None);
        assert_eq!(parse_blob_ref("ldblob://jpg/short"), None);

        // Missing blob returns expected error.
        let mut missing_target = dehydrated.clone();
        let mut partial_resolver = HashMap::new();
        partial_resolver.insert(blobs[0].blob_id.clone(), blobs[0].raw_bytes.clone());
        assert_eq!(
            hydrate_blobs(&mut missing_target, &partial_resolver).unwrap_err(),
            "Missing cloud photo attachment"
        );

        // Malformed ldblob:// reference returns expected error.
        let mut malformed = json!({
            "version": 1,
            "clock": { "dev-a": 1 },
            "entries": [
                make_entry("records", "r1", vec![make_version("dev-a", 1, json!({
                    "id": "r1",
                    "photos": ["ldblob://jpg/not-valid-hex"]
                }))])
            ]
        });
        assert_eq!(
            hydrate_blobs(&mut malformed, &partial_resolver).unwrap_err(),
            "Invalid cloud photo reference"
        );

        // Full roundtrip restores exact original state.
        let mut full_resolver = HashMap::new();
        for blob in &blobs {
            full_resolver.insert(blob.blob_id.clone(), blob.raw_bytes.clone());
        }
        let mut hydrated = dehydrated.clone();
        hydrate_blobs(&mut hydrated, &full_resolver).unwrap();
        assert_eq!(canonical_json(&hydrated), canonical_json(&original));
    }

    #[test]
    fn delta_op_contains_only_changed_entries() {
        let mut entries = Vec::new();
        for idx in 0..100 {
            entries.push(make_entry(
                "records",
                &format!("r-{idx:03}"),
                vec![make_version(
                    "dev-a",
                    1,
                    json!({ "id": format!("r-{idx:03}"), "note": format!("n-{idx}") }),
                )],
            ));
        }

        let prev = json!({
            "version": 1,
            "clock": { "dev-a": 1 },
            "entries": entries,
        });

        // Identical state produces None.
        assert!(compute_delta_op(Some(&prev), &prev).unwrap().is_none());

        // Edit 1 of 100 entries -> delta op has exactly that 1 entry.
        let mut next = prev.clone();
        next["clock"]["dev-a"] = json!(2);
        next["entries"][42] = make_entry(
            "records",
            "r-042",
            vec![make_version(
                "dev-a",
                2,
                json!({ "id": "r-042", "note": "updated" }),
            )],
        );

        let delta = compute_delta_op(Some(&prev), &next).unwrap().unwrap();
        assert_eq!(delta["shard"], "op");
        assert_eq!(delta["version"], 1);
        assert_eq!(delta["clock"], json!({ "dev-a": 2 }));
        let delta_entries = delta["entries"].as_array().unwrap();
        assert_eq!(delta_entries.len(), 1);
        assert_eq!(delta_entries[0]["id"], "r-042");
        assert_eq!(delta_entries[0]["versions"][0]["sequence"], 2);

        // Also check build_meta_shard filters only children, types, supplies.
        let mixed = json!({
            "version": 1,
            "clock": { "dev-a": 2 },
            "entries": [
                make_entry("children", "c1", vec![make_version("dev-a", 1, json!({"id": "c1"}))]),
                make_entry("types", "t1", vec![make_version("dev-a", 1, json!({"id": "t1"}))]),
                make_entry("supplies", "s1", vec![make_version("dev-a", 1, json!({"id": "s1"}))]),
                make_entry("records", "r1", vec![make_version("dev-a", 2, json!({"id": "r1"}))]),
            ]
        });
        let meta = build_meta_shard(&mixed).unwrap();
        assert_eq!(meta["shard"], "meta");
        let meta_collections: Vec<&str> = meta["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["collection"].as_str().unwrap())
            .collect();
        assert_eq!(meta_collections, vec!["children", "supplies", "types"]);
    }

    #[test]
    fn reassemble_merges_checkpoint_meta_and_concurrent_ops_commutatively() {
        assert!(reassemble_state(&[], &[], &[]).unwrap().is_none());

        let checkpoint = json!({
            "version": 1,
            "clock": { "dev-a": 1 },
            "entries": [
                make_entry("children", "c1", vec![make_version("dev-a", 1, json!({"id": "c1", "name": "Old"}))]),
                make_entry("records", "r-keep", vec![make_version("dev-a", 1, json!({"id": "r-keep", "note": "untouched"}))]),
                make_entry("records", "r-upd", vec![make_version("dev-a", 1, json!({"id": "r-upd", "note": "v1"}))]),
                make_entry("records", "r-del", vec![make_version("dev-a", 1, json!({"id": "r-del", "note": "alive"}))]),
                make_entry("records", "r-conflict", vec![make_version("dev-a", 1, json!({"id": "r-conflict", "note": "base"}))]),
            ]
        });

        // Meta shard updates child c1 (must not drop records!).
        let meta_shard = json!({
            "shard": "meta",
            "version": 1,
            "clock": { "dev-a": 2 },
            "entries": [
                make_entry("children", "c1", vec![make_version("dev-a", 2, json!({"id": "c1", "name": "Renamed"}))]),
            ]
        });

        // Op 1 from dev-a: updates r-upd, deletes r-del (tombstone), edits r-conflict, adds r-new.
        let op_a = json!({
            "shard": "op",
            "version": 1,
            "clock": { "dev-a": 3 },
            "entries": [
                make_entry("records", "r-upd", vec![make_version("dev-a", 3, json!({"id": "r-upd", "note": "v2"}))]),
                make_entry("records", "r-del", vec![make_version("dev-a", 3, Value::Null)]),
                make_entry("records", "r-conflict", vec![make_version("dev-a", 3, json!({"id": "r-conflict", "note": "from-a"}))]),
                make_entry("records", "r-new", vec![make_version("dev-a", 3, json!({"id": "r-new", "note": "created"}))]),
            ]
        });

        // Op 2 from dev-b (concurrent with op_a, saw checkpoint {dev-a: 1}): edits r-conflict.
        let op_b = json!({
            "shard": "op",
            "version": 1,
            "clock": { "dev-a": 1, "dev-b": 1 },
            "entries": [
                make_entry("records", "r-conflict", vec![make_version("dev-b", 1, json!({"id": "r-conflict", "note": "from-b"}))]),
            ]
        });

        let merged_ab = reassemble_state(
            std::slice::from_ref(&checkpoint),
            std::slice::from_ref(&meta_shard),
            &[op_a.clone(), op_b.clone()],
        )
        .unwrap()
        .unwrap();

        // Out-of-order delivery must produce byte-identical canonical state.
        let merged_ba = reassemble_state(
            std::slice::from_ref(&checkpoint),
            std::slice::from_ref(&meta_shard),
            &[op_b.clone(), op_a.clone()],
        )
        .unwrap()
        .unwrap();
        assert_eq!(canonical_json(&merged_ab), canonical_json(&merged_ba));

        // Duplicate/idempotent delivery must also produce identical state.
        let merged_dup = reassemble_state(
            &[checkpoint.clone(), checkpoint.clone()],
            &[meta_shard.clone(), meta_shard.clone()],
            &[op_b, op_a, op_b_dup()],
        )
        .unwrap()
        .unwrap();
        assert_eq!(canonical_json(&merged_ab), canonical_json(&merged_dup));

        assert_eq!(merged_ab["clock"], json!({ "dev-a": 3, "dev-b": 1 }));

        let by_id: HashMap<(String, String), &Value> = merged_ab["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    (
                        e["collection"].as_str().unwrap().to_owned(),
                        e["id"].as_str().unwrap().to_owned(),
                    ),
                    e,
                )
            })
            .collect();

        // Untouched entry preserved.
        assert_eq!(
            by_id[&("records".to_owned(), "r-keep".to_owned())]["versions"],
            json!([make_version("dev-a", 1, json!({"id": "r-keep", "note": "untouched"}))])
        );

        // Meta shard superseded old child version.
        assert_eq!(
            by_id[&("children".to_owned(), "c1".to_owned())]["versions"],
            json!([make_version("dev-a", 2, json!({"id": "c1", "name": "Renamed"}))])
        );

        // Newer op superseded older record version.
        assert_eq!(
            by_id[&("records".to_owned(), "r-upd".to_owned())]["versions"],
            json!([make_version("dev-a", 3, json!({"id": "r-upd", "note": "v2"}))])
        );

        // Tombstone superseded alive version.
        assert_eq!(
            by_id[&("records".to_owned(), "r-del".to_owned())]["versions"],
            json!([make_version("dev-a", 3, Value::Null)])
        );

        // New entry created in op is present.
        assert_eq!(
            by_id[&("records".to_owned(), "r-new".to_owned())]["versions"],
            json!([make_version("dev-a", 3, json!({"id": "r-new", "note": "created"}))])
        );

        // Concurrent edits preserve both versions as conflict (base dev-a:1 dropped).
        assert_eq!(
            by_id[&("records".to_owned(), "r-conflict".to_owned())]["versions"],
            json!([
                make_version("dev-a", 3, json!({"id": "r-conflict", "note": "from-a"})),
                make_version("dev-b", 1, json!({"id": "r-conflict", "note": "from-b"})),
            ])
        );

        // Identity collision detection (same dot, different value).
        let conflicting_op = json!({
            "shard": "op",
            "version": 1,
            "clock": { "dev-a": 1 },
            "entries": [
                make_entry("records", "r-keep", vec![make_version("dev-a", 1, json!({"id": "r-keep", "note": "tampered"}))]),
            ]
        });
        assert_eq!(
            reassemble_state(&[checkpoint], &[], &[conflicting_op]).unwrap_err(),
            "Sync identity collision"
        );
    }

    fn op_b_dup() -> Value {
        json!({
            "shard": "op",
            "version": 1,
            "clock": { "dev-a": 1, "dev-b": 1 },
            "entries": [
                make_entry("records", "r-conflict", vec![make_version("dev-b", 1, json!({"id": "r-conflict", "note": "from-b"}))]),
            ]
        })
    }

    #[test]
    fn local_cache_verifies_blob_integrity_and_encrypts_last_pushed() {
        let key = test_key(9);
        let other_key = test_key(42);
        let temp_root =
            std::env::temp_dir().join(format!("little-days-cache-test-{}", uuid::Uuid::new_v4()));
        let cache = LocalSyncCache::new(temp_root.clone());

        let raw_photo = b"binary-photo-contents-12345";
        let digest = Sha256::digest(raw_photo);
        let blob_id = vault::hmac_object_id(&key, "blob", digest.as_slice());

        cache.write_blob(&blob_id, raw_photo).unwrap();
        assert_eq!(cache.read_blob(&key, &blob_id).as_deref(), Some(raw_photo.as_slice()));
        // Different vault key cannot validate HMAC blob_id.
        assert!(cache.read_blob(&other_key, &blob_id).is_none());
        // Path traversal rejected.
        assert!(cache.write_blob("../evil", raw_photo).is_err());
        assert!(cache.read_blob(&key, "../evil").is_none());

        // Tampered cached blob returns None.
        let blob_file = temp_root.join("blobs").join(format!("{blob_id}.bin"));
        fs::write(&blob_file, b"tampered-photo-contents").unwrap();
        assert!(cache.read_blob(&key, &blob_id).is_none());

        // Encrypted last_pushed roundtrip.
        let state = json!({
            "version": 1,
            "clock": { "dev-a": 4 },
            "entries": [
                make_entry("records", "r1", vec![make_version("dev-a", 4, json!({"id": "r1", "note": "secret-diary"}))])
            ]
        });
        cache.write_last_pushed(&key, "acct-1", &state).unwrap();

        // On-disk file is sealed ciphertext, not plaintext JSON.
        let on_disk = fs::read(temp_root.join("last_pushed.ldbin")).unwrap();
        assert_eq!(&on_disk[..4], vault::MAGIC);
        assert!(!String::from_utf8_lossy(&on_disk).contains("secret-diary"));

        assert_eq!(
            cache.read_last_pushed(&key, "acct-1").as_ref().map(canonical_json),
            Some(canonical_json(&state))
        );
        // Wrong account or wrong key returns None.
        assert!(cache.read_last_pushed(&key, "acct-other").is_none());
        assert!(cache.read_last_pushed(&other_key, "acct-1").is_none());

        // Clear removes directory cleanly.
        cache.clear();
        assert!(!temp_root.exists());
    }
}
