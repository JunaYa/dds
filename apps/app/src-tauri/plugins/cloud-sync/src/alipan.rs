use super::*;
use std::collections::{HashMap, HashSet};

pub(crate) const SYNC_FOLDER: &str = "Little-days-sync-v1";
pub(crate) const ROOT_FOLDER: &str = "Little-days";
pub(crate) const APP_FOLDER: &str = "App";
pub(crate) const BACKUPS_FOLDER: &str = "Backups";
pub(crate) const SYNC_SUBFOLDER: &str = "sync";
pub(crate) const META_SUBFOLDER: &str = "meta";
pub(crate) const OPS_SUBFOLDER: &str = "ops";
pub(crate) const CHECKPOINTS_SUBFOLDER: &str = "checkpoints";
pub(crate) const BLOBS_SUBFOLDER: &str = "blobs";

pub(crate) const MANIFEST_MAX_BYTES: usize = 64 * 1024;
pub(crate) const MAX_PULL_FILES: usize = 1000;
pub(crate) const MAX_PULL_BYTES: usize = 100 * 1024 * 1024;

fn is_lower_hex(value: &str, expected_len: usize) -> bool {
    value.len() == expected_len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn is_shard_file(name: &str, prefix: &str) -> bool {
    let Some(rest) = name.strip_prefix(prefix) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix('-') else {
        return false;
    };
    let Some(hex) = rest.strip_suffix(".ldbin") else {
        return false;
    };
    is_lower_hex(hex, 32)
}

pub(crate) fn is_blob_file(name: &str) -> bool {
    name.strip_suffix(".ldblob")
        .is_some_and(|hex| is_lower_hex(hex, 32))
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

pub(crate) fn backup_file_name(now_secs: u64) -> String {
    let days = (now_secs / 86_400) as i64;
    let (year, month, day) = civil_from_days(days);
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    format!("LittleDays-{year:04}-{month:02}-{day:02}-{}.ldbak", &suffix[..8])
}

pub(crate) fn find_folder_in_items(items: &[Value], name: &str) -> Result<Option<String>, String> {
    let matching: Vec<&Value> = items
        .iter()
        .filter(|item| item["name"] == name && item["type"] == "folder")
        .collect();
    if matching.len() > 1 {
        return Err("Multiple Little days sync folders found".into());
    }
    matching
        .first()
        .map(|v| text(v, "file_id").map(str::to_owned))
        .transpose()
}

pub(crate) fn find_file_in_items(items: &[Value], name: &str) -> Result<Option<Value>, String> {
    let matching: Vec<&Value> = items
        .iter()
        .filter(|item| {
            item["name"] == name
                && item["type"] == "file"
                && item["status"].as_str().is_none_or(|s| s == "available")
        })
        .collect();
    if matching.len() > 1 {
        return Err("Multiple cloud files found with the same name".into());
    }
    Ok(matching.first().map(|v| (*v).clone()))
}

pub(crate) fn shard_candidates(items: Vec<Value>, prefix: &str) -> Vec<(String, Value)> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter_map(|file| {
            let name = file["name"].as_str()?;
            if is_shard_file(name, prefix)
                && file["type"] == "file"
                && file["status"].as_str().is_none_or(|s| s == "available")
                && seen.insert(name.to_owned())
            {
                Some((name.to_owned(), file))
            } else {
                None
            }
        })
        .collect()
}

pub(crate) fn available_file_names<F: Fn(&str) -> bool>(items: &[Value], pred: F) -> HashSet<String> {
    items
        .iter()
        .filter_map(|file| {
            let name = file["name"].as_str()?;
            if file["type"] == "file"
                && file["status"].as_str().is_none_or(|s| s == "available")
                && pred(name)
            {
                Some(name.to_owned())
            } else {
                None
            }
        })
        .collect()
}

pub(crate) fn blob_items_map(items: Vec<Value>) -> HashMap<String, Value> {
    let mut map = HashMap::new();
    for file in items {
        if let Some(name) = file["name"].as_str() {
            if is_blob_file(name)
                && file["type"] == "file"
                && file["status"].as_str().is_none_or(|s| s == "available")
            {
                map.entry(name.to_owned()).or_insert(file);
            }
        }
    }
    map
}

pub(crate) fn parse_manifest(bytes: &[u8]) -> Result<vault::VaultManifest, String> {
    serde_json::from_slice(bytes).map_err(|_| "Invalid vault manifest".to_string())
}

pub(crate) fn resolve_passphrase(passphrase: Option<String>) -> Result<(String, Option<String>), String> {
    match passphrase {
        Some(p) if !p.trim().is_empty() => Ok((p, None)),
        _ => {
            let code = vault::generate_recovery_code()?;
            Ok((code.clone(), Some(code)))
        }
    }
}

pub(crate) async fn paginate<F, Fut>(mut fetch: F) -> Result<Vec<Value>, String>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    let mut items = Vec::new();
    let mut marker = String::new();
    let mut markers = std::collections::HashSet::new();
    loop {
        let page = fetch(marker).await?;
        items.extend(
            page["items"]
                .as_array()
                .ok_or("Invalid cloud listing")?
                .iter()
                .cloned(),
        );
        if items.len() > 5000 {
            return Err("Sync directory contains too many files".into());
        }
        marker = page["next_marker"].as_str().unwrap_or("").into();
        if marker.is_empty() {
            break;
        }
        if !markers.insert(marker.clone()) {
            return Err("Invalid cloud pagination".into());
        }
    }
    Ok(items)
}

pub(crate) fn verify_snapshot(name: &str, bytes: Vec<u8>) -> Result<String, String> {
    let hash = format!("{:x}", Sha256::digest(&bytes));
    if !name.starts_with(&format!("{hash}-")) {
        return Err("Cloud file checksum does not match".into());
    }
    String::from_utf8(bytes).map_err(|_| "Invalid cloud file encoding".into())
}

pub(crate) fn pull_candidates(items: Vec<Value>) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .filter(|file| {
            let name = file["name"].as_str().unwrap_or("");
            snapshot_name(name)
                && file["type"] == "file"
                && file["status"].as_str().is_none_or(|s| s == "available")
                && seen.insert(name[..64].to_owned())
        })
        .collect()
}

impl<R: Runtime> Cloud<R> {
    async fn files(&self, token: &Credential, parent: &str) -> Result<Vec<Value>, String> {
        paginate(|marker| async move {
            self.api(
                token,
                "/adrive/v1.0/openFile/list",
                json!({"drive_id":token.drive,"parent_file_id":parent,"limit":100,"marker":marker,"fields":"*"}),
            )
            .await
        })
        .await
    }
    async fn find_child_folder(
        &self,
        token: &Credential,
        parent: &str,
        name: &str,
    ) -> Result<Option<String>, String> {
        let items = self.files(token, parent).await?;
        find_folder_in_items(&items, name)
    }
    async fn ensure_child_folder(
        &self,
        token: &Credential,
        parent: &str,
        name: &str,
    ) -> Result<String, String> {
        if let Some(id) = self.find_child_folder(token, parent, name).await? {
            return Ok(id);
        }
        let created = self
            .api(
                token,
                "/adrive/v1.0/openFile/create",
                json!({
                    "drive_id": token.drive,
                    "parent_file_id": parent,
                    "name": name,
                    "type": "folder",
                    "check_name_mode": "refuse",
                }),
            )
            .await;
        match created {
            Ok(v) => Ok(text(&v, "file_id")?.into()),
            Err(error) => self
                .find_child_folder(token, parent, name)
                .await?
                .ok_or(error),
        }
    }
    async fn download_bytes(
        &self,
        token: &Credential,
        file: &Value,
        max_bytes: usize,
    ) -> Result<Vec<u8>, String> {
        let url = self
            .api(
                token,
                "/adrive/v1.0/openFile/getDownloadUrl",
                json!({"drive_id": token.drive, "file_id": text(file, "file_id")?}),
            )
            .await?;
        let address = signed_url(text(&url, "url")?, ALIPAN_OSS_SUFFIXES)?;
        // Never forward OAuth credentials to a signed object-storage URL.
        let response = self
            .client
            .get(address)
            .header("Range", format!("bytes=0-{max_bytes}"))
            .send()
            .await
            .map_err(|_| "Cloud download failed")?;
        if !response.status().is_success() {
            return Err("Cloud download failed".into());
        }
        bounded(response, max_bytes).await
    }
    async fn upload_binary(
        &self,
        token: &Credential,
        parent: &str,
        name: &str,
        bytes: Vec<u8>,
        allow_existing: bool,
    ) -> Result<(), String> {
        let body = json!({
            "drive_id": token.drive,
            "parent_file_id": parent,
            "name": name,
            "type": "file",
            "check_name_mode": "refuse",
            "size": bytes.len(),
            "part_info_list": [{"part_number": 1}],
        });
        let created = match self.api(token, "/adrive/v1.0/openFile/create", body).await {
            Ok(v) => v,
            Err(err) => {
                if allow_existing {
                    let items = self.files(token, parent).await?;
                    if find_file_in_items(&items, name)?.is_some() {
                        return Ok(());
                    }
                }
                return Err(err);
            }
        };
        if created["exist"].as_bool() == Some(true) {
            return if allow_existing {
                Ok(())
            } else {
                Err("Cloud file already exists".into())
            };
        }
        if created["rapid_upload"].as_bool() == Some(true) {
            return Ok(());
        }
        let url = signed_url(
            text(&created["part_info_list"][0], "upload_url")?,
            ALIPAN_OSS_SUFFIXES,
        )?;
        let response = self
            .client
            .put(url)
            .body(bytes)
            .send()
            .await
            .map_err(|_| "Cloud upload failed")?;
        if !response.status().is_success() {
            return Err("Cloud upload failed".into());
        }
        self.api(
            token,
            "/adrive/v1.0/openFile/complete",
            json!({
                "drive_id": token.drive,
                "file_id": text(&created, "file_id")?,
                "upload_id": text(&created, "upload_id")?,
            }),
        )
        .await?;
        Ok(())
    }
    async fn find_app_manifest(
        &self,
        token: &Credential,
    ) -> Result<Option<(String, String, vault::VaultManifest)>, String> {
        let Some(root_id) = self.find_child_folder(token, &token.parent, ROOT_FOLDER).await? else {
            return Ok(None);
        };
        let Some(app_id) = self.find_child_folder(token, &root_id, APP_FOLDER).await? else {
            return Ok(None);
        };
        let app_items = self.files(token, &app_id).await?;
        let Some(manifest_file) = find_file_in_items(&app_items, vault::VAULT_MANIFEST_NAME)? else {
            return Ok(None);
        };
        let bytes = self.download_bytes(token, &manifest_file, MANIFEST_MAX_BYTES).await?;
        let manifest = parse_manifest(&bytes)?;
        Ok(Some((root_id, app_id, manifest)))
    }
    async fn require_unlocked_vault(
        &self,
        token: &Credential,
    ) -> Result<(vault::VaultKey, String, String), String> {
        let Some((root_id, app_id, manifest)) = self.find_app_manifest(token).await? else {
            return Err("Set up sync encryption passphrase before syncing".into());
        };
        match self.load_vault_key("alipan", &token.account)? {
            Some(key) if key.key_id_hex() == manifest.key_id => Ok((key, root_id, app_id)),
            _ => Err("Sync encryption is locked. Enter your passphrase to unlock".into()),
        }
    }
    pub(super) async fn ali_vault_status(&self) -> Result<Value, String> {
        if client_id().is_err() {
            return Ok(json!({"state": "disconnected"}));
        }
        let Ok(token) = self.credentials(None) else {
            return Ok(json!({"state": "disconnected"}));
        };
        let Some((_root_id, _app_id, manifest)) = self.find_app_manifest(&token).await? else {
            return Ok(json!({"state": "uninitialized"}));
        };
        match self.load_vault_key("alipan", &token.account)? {
            Some(key) if key.key_id_hex() == manifest.key_id => {
                Ok(json!({"state": "unlocked", "keyId": manifest.key_id}))
            }
            _ => Ok(json!({"state": "locked", "keyId": manifest.key_id})),
        }
    }
    pub(super) async fn ali_vault_setup(&self, passphrase: Option<String>) -> Result<Value, String> {
        let token = self.credentials(None)?;
        let root_id = self.ensure_child_folder(&token, &token.parent, ROOT_FOLDER).await?;
        let app_id = self.ensure_child_folder(&token, &root_id, APP_FOLDER).await?;
        let app_items = self.files(&token, &app_id).await?;
        if find_file_in_items(&app_items, vault::VAULT_MANIFEST_NAME)?.is_some() {
            return Err("Sync encryption is already set up. Unlock it with your passphrase.".into());
        }
        let (pass, generated) = resolve_passphrase(passphrase)?;
        let (manifest, key) = vault::create_manifest(&pass, &token.account)?;
        let bytes = serde_json::to_vec(&manifest).map_err(|_| "Could not encode vault manifest")?;
        if let Err(err) = self
            .upload_binary(&token, &app_id, vault::VAULT_MANIFEST_NAME, bytes, false)
            .await
        {
            if err == "Cloud file already exists" {
                return Err("Sync encryption is already set up. Unlock it with your passphrase.".into());
            }
            return Err(err);
        }
        self.save_vault_key("alipan", &token.account, Some(&key))?;
        Ok(match generated {
            Some(code) => json!({"state": "unlocked", "keyId": manifest.key_id, "recoveryCode": code}),
            None => json!({"state": "unlocked", "keyId": manifest.key_id}),
        })
    }
    pub(super) async fn ali_vault_unlock(&self, passphrase: String) -> Result<Value, String> {
        let token = self.credentials(None)?;
        let Some((_root_id, _app_id, manifest)) = self.find_app_manifest(&token).await? else {
            return Err("Set up sync encryption first".into());
        };
        let key = vault::unlock_manifest(&manifest, &passphrase, &token.account)?;
        self.save_vault_key("alipan", &token.account, Some(&key))?;
        Ok(json!({"state": "unlocked", "keyId": manifest.key_id}))
    }
    pub(super) async fn ali_pull(&self, token: &Credential) -> Result<Value, String> {
        let (key, _root_id, app_id) = self.require_unlocked_vault(token).await?;
        let mut checkpoints = Vec::new();
        let mut metas = Vec::new();
        let mut ops = Vec::new();
        let mut total_files = 0usize;
        let mut total_bytes = 0usize;

        if let Some(sync_id) = self.find_child_folder(token, &app_id, SYNC_SUBFOLDER).await? {
            for (subfolder, prefix, kind, dest) in [
                (CHECKPOINTS_SUBFOLDER, "cp", vault::ObjectKind::Checkpoint, &mut checkpoints),
                (META_SUBFOLDER, "meta", vault::ObjectKind::Meta, &mut metas),
                (OPS_SUBFOLDER, "op", vault::ObjectKind::Op, &mut ops),
            ] {
                if let Some(dir_id) = self.find_child_folder(token, &sync_id, subfolder).await? {
                    let files = shard_candidates(self.files(token, &dir_id).await?, prefix);
                    for (name, file) in files {
                        if total_files >= MAX_PULL_FILES {
                            return Err("Sync history requires maintenance; no data was removed".into());
                        }
                        let enc = self.download_bytes(token, &file, MAX_BYTES).await?;
                        let plain = vault::open_payload(&key, kind, &token.account, &name, &enc, MAX_BYTES)?;
                        total_files += 1;
                        total_bytes += plain.len();
                        if total_bytes > MAX_PULL_BYTES {
                            return Err("Sync history exceeds download limit".into());
                        }
                        let parsed: Value = serde_json::from_slice(&plain)
                            .map_err(|_| "Invalid sync data".to_string())?;
                        dest.push(parsed);
                    }
                }
            }
        }

        let mut snapshots = Vec::new();
        if let Some(mut state) = sharding::reassemble_state(&checkpoints, &metas, &ops)? {
            let blob_refs = sharding::collect_blob_refs(&state);
            if !blob_refs.is_empty() {
                let cache = self.sync_cache("alipan", &token.account)?;
                let mut resolver: HashMap<String, Vec<u8>> = HashMap::new();
                let mut missing: Vec<String> = Vec::new();
                let mut seen_missing = HashSet::new();
                for (_ext, blob_id) in &blob_refs {
                    if resolver.contains_key(blob_id) {
                        continue;
                    }
                    if let Some(raw) = cache.read_blob(&key, blob_id) {
                        resolver.insert(blob_id.clone(), raw);
                    } else if seen_missing.insert(blob_id.clone()) {
                        missing.push(blob_id.clone());
                    }
                }
                if !missing.is_empty() {
                    let blobs_id = self
                        .find_child_folder(token, &app_id, BLOBS_SUBFOLDER)
                        .await?
                        .ok_or_else(|| "Missing cloud photo attachment".to_string())?;
                    let blob_items = blob_items_map(self.files(token, &blobs_id).await?);
                    for blob_id in missing {
                        let file_name = format!("{blob_id}.ldblob");
                        let file = blob_items
                            .get(&file_name)
                            .ok_or_else(|| "Missing cloud photo attachment".to_string())?;
                        let enc = self.download_bytes(token, file, MAX_BYTES).await?;
                        let raw = vault::open_payload(
                            &key,
                            vault::ObjectKind::Blob,
                            &token.account,
                            &file_name,
                            &enc,
                            sharding::MAX_BLOB_BYTES,
                        )?;
                        let digest = Sha256::digest(&raw);
                        if vault::hmac_object_id(&key, "blob", digest.as_slice()) != blob_id {
                            return Err("Cloud photo checksum does not match".into());
                        }
                        total_bytes += raw.len();
                        if total_bytes > MAX_PULL_BYTES {
                            return Err("Sync history exceeds download limit".into());
                        }
                        let _ = cache.write_blob(&blob_id, &raw);
                        resolver.insert(blob_id, raw);
                    }
                }
                sharding::hydrate_blobs(&mut state, &resolver)?;
            }
            let snapshot = serde_json::to_string(&state).map_err(|_| "Invalid sync data")?;
            snapshots.push(snapshot);
        }

        // Legacy migration read: include any v1 snapshots if the legacy folder exists.
        if let Some(legacy_id) = self.find_child_folder(token, &token.parent, SYNC_FOLDER).await? {
            let legacy_files = pull_candidates(self.files(token, &legacy_id).await?);
            for file in legacy_files {
                if total_files >= MAX_PULL_FILES {
                    return Err("Sync history requires maintenance; no data was removed".into());
                }
                let bytes = self.download_bytes(token, &file, MAX_BYTES).await?;
                let content = verify_snapshot(text(&file, "name")?, bytes)?;
                total_files += 1;
                total_bytes += content.len();
                if total_bytes > MAX_PULL_BYTES {
                    return Err("Sync history exceeds download limit".into());
                }
                snapshots.push(content);
            }
        }

        Ok(json!({"account": token.account, "snapshots": snapshots}))
    }
    pub(super) async fn ali_push(&self, token: &Credential, _hash_name: &str, content: &str) -> Result<(), String> {
        let (key, _root_id, app_id) = self.require_unlocked_vault(token).await?;
        let mut state: Value = serde_json::from_str(content).map_err(|_| "Invalid sync data")?;
        let cache = self.sync_cache("alipan", &token.account)?;

        let blobs = sharding::extract_blobs(&mut state, &key)?;
        if !blobs.is_empty() {
            let blobs_id = self.ensure_child_folder(token, &app_id, BLOBS_SUBFOLDER).await?;
            let blob_items = self.files(token, &blobs_id).await?;
            let mut existing_blobs = available_file_names(&blob_items, is_blob_file);
            for blob in blobs {
                let file_name = format!("{}.ldblob", blob.blob_id);
                if !existing_blobs.contains(&file_name) {
                    let sealed = vault::seal_payload(
                        &key,
                        vault::ObjectKind::Blob,
                        &token.account,
                        &file_name,
                        &blob.raw_bytes,
                        false,
                    )?;
                    self.upload_binary(token, &blobs_id, &file_name, sealed, true).await?;
                    existing_blobs.insert(file_name);
                }
                let _ = cache.write_blob(&blob.blob_id, &blob.raw_bytes);
            }
        }

        let sync_id = self.ensure_child_folder(token, &app_id, SYNC_SUBFOLDER).await?;
        let meta_dir_id = self.ensure_child_folder(token, &sync_id, META_SUBFOLDER).await?;
        let ops_dir_id = self.ensure_child_folder(token, &sync_id, OPS_SUBFOLDER).await?;
        let cp_dir_id = self.ensure_child_folder(token, &sync_id, CHECKPOINTS_SUBFOLDER).await?;

        let meta_shard = sharding::build_meta_shard(&state)?;
        let meta_canon = sharding::canonical_json(&meta_shard);
        let meta_id = vault::hmac_object_id(&key, "meta", meta_canon.as_bytes());
        let meta_name = format!("meta-{meta_id}.ldbin");
        let existing_metas =
            available_file_names(&self.files(token, &meta_dir_id).await?, |n| is_shard_file(n, "meta"));
        if !existing_metas.contains(&meta_name) {
            let sealed = vault::seal_payload(
                &key,
                vault::ObjectKind::Meta,
                &token.account,
                &meta_name,
                meta_canon.as_bytes(),
                true,
            )?;
            self.upload_binary(token, &meta_dir_id, &meta_name, sealed, true).await?;
        }

        let prev = cache.read_last_pushed(&key, &token.account);
        let existing_cps =
            available_file_names(&self.files(token, &cp_dir_id).await?, |n| is_shard_file(n, "cp"));
        let existing_ops =
            available_file_names(&self.files(token, &ops_dir_id).await?, |n| is_shard_file(n, "op"));

        if existing_cps.is_empty()
            || existing_ops.len() >= sharding::CHECKPOINT_OP_THRESHOLD
            || prev.is_none()
        {
            let cp_canon = sharding::canonical_json(&state);
            let cp_id = vault::hmac_object_id(&key, "cp", cp_canon.as_bytes());
            let cp_name = format!("cp-{cp_id}.ldbin");
            if !existing_cps.contains(&cp_name) {
                let sealed = vault::seal_payload(
                    &key,
                    vault::ObjectKind::Checkpoint,
                    &token.account,
                    &cp_name,
                    cp_canon.as_bytes(),
                    true,
                )?;
                self.upload_binary(token, &cp_dir_id, &cp_name, sealed, true).await?;
            }
        } else if let Some(op) = sharding::compute_delta_op(prev.as_ref(), &state)? {
            let op_canon = sharding::canonical_json(&op);
            let op_id = vault::hmac_object_id(&key, "op", op_canon.as_bytes());
            let op_name = format!("op-{op_id}.ldbin");
            if !existing_ops.contains(&op_name) {
                let sealed = vault::seal_payload(
                    &key,
                    vault::ObjectKind::Op,
                    &token.account,
                    &op_name,
                    op_canon.as_bytes(),
                    true,
                )?;
                self.upload_binary(token, &ops_dir_id, &op_name, sealed, true).await?;
            }
        }

        let _ = cache.write_last_pushed(&key, &token.account, &state);
        Ok(())
    }
    pub(super) async fn ali_backup_push(&self, token: &Credential, content: &str) -> Result<Value, String> {
        let (key, root_id, _app_id) = self.require_unlocked_vault(token).await?;
        let backups_id = self.ensure_child_folder(token, &root_id, BACKUPS_FOLDER).await?;
        let file_name = backup_file_name(crate::now());
        let sealed = vault::seal_payload(
            &key,
            vault::ObjectKind::Backup,
            &token.account,
            &file_name,
            content.as_bytes(),
            true,
        )?;
        self.upload_binary(token, &backups_id, &file_name, sealed, false).await?;
        Ok(json!({"name": file_name, "folder": format!("{ROOT_FOLDER}/{BACKUPS_FOLDER}")}))
    }
}
pub(crate) fn snapshot_name(name: &str) -> bool {
    name.len() == 106 && name.as_bytes()[..64].iter().all(u8::is_ascii_hexdigit) && name.as_bytes()[64] == b'-' && name.ends_with(".json") && uuid::Uuid::parse_str(&name[65..101]).is_ok()
}
pub(crate) const ALIPAN_OSS_SUFFIXES: &[&str] = &[".aliyuncs.com", ".alicloudccp.com", ".alipan.com", ".aliyundrive.com"];

pub(crate) fn signed_url(value: &str, suffixes: &[&str]) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(value).map_err(|_| "Invalid cloud URL")?;
    let host = url.host_str().ok_or("Invalid cloud URL")?;
    let is_ip_literal = host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[');
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || is_ip_literal
        || !suffixes
            .iter()
            .any(|suffix| host.len() > suffix.len() && host.ends_with(suffix))
    {
        return Err("Unexpected cloud storage URL".into());
    }
    Ok(url)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn rejects_untrusted_signed_urls() {
        for value in ["http://oss.aliyuncs.com/a", "https://aliyuncs.com.evil.test/a", "https://localhost/a", "https://x.aliyuncs.com:444/a", "https://user@x.aliyuncs.com/a"] { assert!(signed_url(value, ALIPAN_OSS_SUFFIXES).is_err()); }
        assert!(signed_url("https://bucket.oss-cn-hangzhou.aliyuncs.com/path?signature=x", ALIPAN_OSS_SUFFIXES).is_ok());
    }
    #[test] fn rejects_ip_literals_and_honours_suffix_list() {
        assert!(signed_url("https://127.0.0.1/a", ALIPAN_OSS_SUFFIXES).is_err());
        assert!(signed_url("https://127.0.0.1/a", &[".1"]).is_err());
        assert!(signed_url("https://[::1]/a", ALIPAN_OSS_SUFFIXES).is_err());
        assert!(signed_url("https://cn-beijing-data.aliyundrive.net/a", ALIPAN_OSS_SUFFIXES).is_err());
    }
    #[test] fn validates_snapshot_names() {
        let name = format!("{}-{}.json","a".repeat(64),uuid::Uuid::new_v4());
        assert!(snapshot_name(&name)); assert!(!snapshot_name("../../data.json"));
    }
    #[tokio::test(flavor = "current_thread")]
    async fn paginate_rejects_marker_cycles_and_overflow() {
        let ok = paginate(|marker| async move {
            match marker.as_str() {
                "" => Ok(json!({"items": [{"id": 1}], "next_marker": "m1"})),
                "m1" => Ok(json!({"items": [{"id": 2}], "next_marker": ""})),
                _ => unreachable!(),
            }
        })
        .await
        .unwrap();
        assert_eq!(ok.len(), 2);

        let cycle = paginate(|marker| async move {
            match marker.as_str() {
                "" => Ok(json!({"items": [{"id": 1}], "next_marker": "m1"})),
                "m1" => Ok(json!({"items": [{"id": 2}], "next_marker": "m2"})),
                "m2" => Ok(json!({"items": [{"id": 3}], "next_marker": "m1"})),
                _ => unreachable!(),
            }
        })
        .await;
        assert_eq!(cycle.unwrap_err(), "Invalid cloud pagination");

        let mut page_num = 0usize;
        let overflow = paginate(|_marker| {
            page_num += 1;
            let current = page_num;
            async move {
                let batch: Vec<Value> = (0..1000).map(|i| json!({"id": current * 1000 + i})).collect();
                Ok(json!({"items": batch, "next_marker": format!("m{current}")}))
            }
        })
        .await;
        assert_eq!(overflow.unwrap_err(), "Sync directory contains too many files");
    }
    #[test]
    fn verify_snapshot_rejects_checksum_mismatch() {
        let content = r#"{"version":1,"entries":[],"clock":{}}"#;
        let hash = format!("{:x}", Sha256::digest(content.as_bytes()));
        let good_name = format!("{hash}-{}.json", uuid::Uuid::new_v4());
        assert_eq!(verify_snapshot(&good_name, content.as_bytes().to_vec()).unwrap(), content);

        let bad_name = format!("{}-{}.json", "0".repeat(64), uuid::Uuid::new_v4());
        assert_eq!(
            verify_snapshot(&bad_name, content.as_bytes().to_vec()).unwrap_err(),
            "Cloud file checksum does not match"
        );

        let invalid_utf8 = vec![0xff, 0xfe, 0xfd];
        let invalid_hash = format!("{:x}", Sha256::digest(&invalid_utf8));
        let utf8_name = format!("{invalid_hash}-{}.json", uuid::Uuid::new_v4());
        assert_eq!(
            verify_snapshot(&utf8_name, invalid_utf8).unwrap_err(),
            "Invalid cloud file encoding"
        );
    }
    #[test]
    fn pull_candidates_skip_partial_and_foreign_files() {
        let hash_a = "a".repeat(64);
        let hash_b = "b".repeat(64);
        let hash_c = "c".repeat(64);
        let valid_available = format!("{hash_a}-{}.json", uuid::Uuid::new_v4());
        let duplicate_hash = format!("{hash_a}-{}.json", uuid::Uuid::new_v4());
        let uploading = format!("{hash_b}-{}.json", uuid::Uuid::new_v4());
        let folder_same_shape = format!("{hash_c}-{}.json", uuid::Uuid::new_v4());

        let items = vec![
            json!({"file_id": "1", "name": valid_available, "type": "file", "status": "available"}),
            json!({"file_id": "2", "name": uploading, "type": "file", "status": "uploading"}),
            json!({"file_id": "3", "name": folder_same_shape, "type": "folder", "status": "available"}),
            json!({"file_id": "4", "name": "../x.json", "type": "file", "status": "available"}),
            json!({"file_id": "5", "name": duplicate_hash, "type": "file", "status": "available"}),
        ];

        let kept = pull_candidates(items);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0]["file_id"], "1");

        // Missing status is treated as available.
        let missing_status_name = format!("{hash_b}-{}.json", uuid::Uuid::new_v4());
        let kept_missing_status = pull_candidates(vec![
            json!({"file_id": "6", "name": missing_status_name, "type": "file"}),
        ]);
        assert_eq!(kept_missing_status.len(), 1);
        assert_eq!(kept_missing_status[0]["file_id"], "6");
    }

    #[test]
    fn validates_shard_and_blob_filenames() {
        let hex32 = "0123456789abcdef0123456789abcdef";
        assert!(is_shard_file(&format!("cp-{hex32}.ldbin"), "cp"));
        assert!(is_shard_file(&format!("meta-{hex32}.ldbin"), "meta"));
        assert!(is_shard_file(&format!("op-{hex32}.ldbin"), "op"));
        assert!(!is_shard_file(&format!("op-{hex32}.ldbin"), "cp"));
        assert!(!is_shard_file(&format!("cp-{}.ldbin", hex32.to_uppercase()), "cp"));
        assert!(!is_shard_file(&format!("cp-{}.ldbin", &hex32[..31]), "cp"));
        assert!(!is_shard_file(&format!("cp-{hex32}0.ldbin"), "cp"));
        assert!(!is_shard_file(&format!("cp-{hex32}.json"), "cp"));
        assert!(!is_shard_file(&format!("../cp-{hex32}.ldbin"), "cp"));

        assert!(is_blob_file(&format!("{hex32}.ldblob")));
        assert!(!is_blob_file(&format!("{}.ldblob", hex32.to_uppercase())));
        assert!(!is_blob_file(&format!("{}.ldblob", &hex32[..31])));
        assert!(!is_blob_file(&format!("{hex32}.ldbin")));
        assert!(!is_blob_file(&format!("sub/{hex32}.ldblob")));
    }

    #[test]
    fn formats_backup_filenames_with_utc_date() {
        // 1970-01-01T00:00:00Z
        let epoch = backup_file_name(0);
        assert!(epoch.starts_with("LittleDays-1970-01-01-"), "{epoch}");
        assert!(epoch.ends_with(".ldbak"), "{epoch}");
        assert_eq!(epoch.len(), "LittleDays-1970-01-01-".len() + 8 + ".ldbak".len());
        let suffix = &epoch["LittleDays-1970-01-01-".len()..epoch.len() - ".ldbak".len()];
        assert!(is_lower_hex(suffix, 8), "invalid hex suffix: {suffix}");

        // 2024-02-29T12:34:56Z (leap day): 19782 * 86400 + 45296 = 1_709_210_096
        let leap = backup_file_name(1_709_210_096);
        assert!(leap.starts_with("LittleDays-2024-02-29-"), "{leap}");
        assert!(leap.ends_with(".ldbak"), "{leap}");

        // 2026-12-15T09:21:19Z: 20802 * 86400 + 33679 = 1_797_326_479
        let dec2026 = backup_file_name(1_797_326_479);
        assert!(dec2026.starts_with("LittleDays-2026-12-15-"), "{dec2026}");
        assert!(dec2026.ends_with(".ldbak"), "{dec2026}");
    }
}
