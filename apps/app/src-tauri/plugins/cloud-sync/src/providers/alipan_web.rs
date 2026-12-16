use super::*;

pub(super) struct AlipanWeb;

#[cfg(not(feature = "alipan-web"))]
const DISABLED_STATUS: &str = r#"{"configured":false,"connected":false}"#;
#[cfg(not(feature = "alipan-web"))]
const DISABLED_ERROR: &str = "Alipan web session is not enabled in this build";

#[cfg(not(feature = "alipan-web"))]
fn disabled_status() -> Value {
    serde_json::from_str(DISABLED_STATUS).expect("valid disabled status JSON")
}

#[cfg(not(feature = "alipan-web"))]
impl<R: Runtime> CloudProvider<R> for AlipanWeb {
    fn status<'a>(&self, _cloud: &'a Cloud<R>) -> CloudResult<'a, Value> {
        Box::pin(async { Ok(disabled_status()) })
    }
    fn pull<'a>(&self, _cloud: &'a Cloud<R>, _account: &'a str) -> CloudResult<'a, Value> {
        Box::pin(async { Err(DISABLED_ERROR.into()) })
    }
    fn push<'a>(&self, _cloud: &'a Cloud<R>, _account: &'a str, _name: &'a str, _content: &'a str) -> CloudResult<'a, Value> {
        Box::pin(async { Err(DISABLED_ERROR.into()) })
    }
    fn begin_auth<'a>(&self, _cloud: &'a Cloud<R>) -> CloudResult<'a, Value> {
        Box::pin(async { Err(DISABLED_ERROR.into()) })
    }
    fn poll_auth<'a>(&self, _cloud: &'a Cloud<R>) -> CloudResult<'a, bool> {
        Box::pin(async { Err(DISABLED_ERROR.into()) })
    }
    fn disconnect<'a>(&self, _cloud: &'a Cloud<R>) -> CloudResult<'a, ()> {
        Box::pin(async { Err(DISABLED_ERROR.into()) })
    }
    fn vault_status<'a>(&self, _cloud: &'a Cloud<R>) -> CloudResult<'a, Value> {
        Box::pin(async { Ok(json!({"state": "unsupported"})) })
    }
    fn vault_setup<'a>(&self, _cloud: &'a Cloud<R>, _passphrase: Option<String>) -> CloudResult<'a, Value> {
        Box::pin(async { Err(DISABLED_ERROR.into()) })
    }
    fn vault_unlock<'a>(&self, _cloud: &'a Cloud<R>, _passphrase: String) -> CloudResult<'a, Value> {
        Box::pin(async { Err(DISABLED_ERROR.into()) })
    }
    fn backup_push<'a>(&self, _cloud: &'a Cloud<R>, _account: &'a str, _content: &'a str) -> CloudResult<'a, Value> {
        Box::pin(async { Err(DISABLED_ERROR.into()) })
    }
}

#[cfg(feature = "alipan-web")]
use std::collections::{HashMap, HashSet};
#[cfg(feature = "alipan-web")]
use reqwest::header::{LOCATION, REFERER, USER_AGENT};
#[cfg(feature = "alipan-web")]
use crate::alipan::{
    available_file_names, backup_file_name, blob_items_map, find_file_in_items,
    find_folder_in_items, is_blob_file, is_shard_file, paginate, parse_manifest, pull_candidates,
    resolve_passphrase, shard_candidates, signed_url, verify_snapshot, APP_FOLDER, BACKUPS_FOLDER,
    BLOBS_SUBFOLDER, CHECKPOINTS_SUBFOLDER, MANIFEST_MAX_BYTES, MAX_PULL_BYTES, MAX_PULL_FILES,
    META_SUBFOLDER, OPS_SUBFOLDER, ROOT_FOLDER, SYNC_FOLDER, SYNC_SUBFOLDER,
};
#[cfg(feature = "alipan-web")]
use crate::alipan_web::{api, login, protocol, WebCredential};

#[cfg(all(feature = "alipan-web", test))]
pub(crate) fn oss_get(
    client: &reqwest::Client,
    url: &str,
) -> Result<reqwest::RequestBuilder, String> {
    oss_get_with_options(client, url, Some(protocol::OSS_REFERER), true)
}

#[cfg(feature = "alipan-web")]
fn oss_get_with_options(
    client: &reqwest::Client,
    url: &str,
    referer: Option<&str>,
    with_range: bool,
) -> Result<reqwest::RequestBuilder, String> {
    let address = signed_url(url, protocol::WEB_OSS_SUFFIXES)?;
    // Never forward session credentials to a signed object-storage URL.
    let mut req = client
        .get(address)
        .header(USER_AGENT, protocol::OSS_USER_AGENT);
    if let Some(ref_val) = referer {
        req = req.header(REFERER, ref_val);
    }
    if with_range {
        req = req.header("Range", format!("bytes=0-{MAX_BYTES}"));
    }
    Ok(req)
}

#[cfg(feature = "alipan-web")]
pub(crate) fn extract_oss_error_code(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let start = text.find("<Code>")? + 6;
    let end = text[start..].find("</Code>")? + start;
    let code = text[start..end].trim();
    if code.is_empty()
        || code.len() > 48
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return None;
    }
    Some(code.to_owned())
}

#[cfg(feature = "alipan-web")]
pub(crate) fn resolve_oss_redirect(
    base_url: &str,
    location: &str,
) -> Result<String, String> {
    let base = signed_url(base_url, protocol::WEB_OSS_SUFFIXES)?;
    let joined = base.join(location).map_err(|_| "Invalid cloud URL")?;
    let validated = signed_url(joined.as_str(), protocol::WEB_OSS_SUFFIXES)?;
    Ok(validated.into())
}

#[cfg(feature = "alipan-web")]
pub(crate) fn oss_put(
    client: &reqwest::Client,
    url: &str,
) -> Result<reqwest::RequestBuilder, String> {
    let address = signed_url(url, protocol::WEB_OSS_SUFFIXES)?;
    // Never forward session credentials to a signed object-storage URL.
    Ok(client
        .put(address)
        .header(REFERER, protocol::OSS_REFERER))
}

#[cfg(feature = "alipan-web")]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CreateOutcome {
    Rapid,
    PreHashMatched,
    Exist,
    Upload {
        file_id: String,
        upload_id: String,
        url: String,
    },
}

#[cfg(feature = "alipan-web")]
pub(crate) fn classify_create(status: u16, body: &Value) -> Result<CreateOutcome, String> {
    if status == 409 && body["code"].as_str() == Some(protocol::PRE_HASH_MATCHED_CODE) {
        return Ok(CreateOutcome::PreHashMatched);
    }
    if !(200..300).contains(&status) {
        return Err(api::map_status(status, &[]));
    }
    if body["exist"].as_bool() == Some(true) {
        return Ok(CreateOutcome::Exist);
    }
    if body["rapid_upload"].as_bool() == Some(true) {
        return Ok(CreateOutcome::Rapid);
    }
    let file_id = text(body, "file_id")?.to_owned();
    let upload_id = text(body, "upload_id")?.to_owned();
    let url = text(&body["part_info_list"][0], "upload_url")?.to_owned();
    Ok(CreateOutcome::Upload {
        file_id,
        upload_id,
        url,
    })
}

#[cfg(feature = "alipan-web")]
async fn list_files<R: Runtime>(
    cloud: &Cloud<R>,
    cred: WebCredential,
    parent: &str,
) -> Result<(Vec<Value>, WebCredential), String> {
    let state = Mutex::new(cred);
    let state_ref = &state;
    let items = paginate(|marker| async move {
        let current = state_ref.lock().await.clone();
        let body = json!({
            "drive_id": current.drive_id,
            "parent_file_id": parent,
            "limit": 100,
            "marker": marker,
        });
        let (page, updated) = api::call(cloud, current, protocol::LIST_URL, body).await?;
        *state_ref.lock().await = updated;
        Ok(page)
    })
    .await?;
    Ok((items, state.into_inner()))
}

#[cfg(feature = "alipan-web")]
async fn find_child_folder<R: Runtime>(
    cloud: &Cloud<R>,
    cred: WebCredential,
    parent_id: &str,
    name: &str,
) -> Result<(Option<String>, WebCredential), String> {
    let (items, cred) = list_files(cloud, cred, parent_id).await?;
    let found = find_folder_in_items(&items, name)?;
    Ok((found, cred))
}

#[cfg(feature = "alipan-web")]
async fn ensure_child_folder<R: Runtime>(
    cloud: &Cloud<R>,
    cred: WebCredential,
    parent_id: &str,
    name: &str,
) -> Result<(String, WebCredential), String> {
    let (found, mut cred) = find_child_folder(cloud, cred, parent_id, name).await?;
    if let Some(id) = found {
        return Ok((id, cred));
    }
    let body = json!({
        "drive_id": cred.drive_id,
        "parent_file_id": parent_id,
        "name": name,
        "type": "folder",
        "check_name_mode": "refuse",
    });
    match api::call(cloud, cred.clone(), protocol::CREATE_URL, body).await {
        Ok((created, updated)) => {
            cred = updated;
            Ok((text(&created, "file_id")?.to_owned(), cred))
        }
        Err(error) => {
            let (retry_found, updated) = find_child_folder(cloud, cred, parent_id, name).await?;
            cred = updated;
            let id = retry_found.ok_or(error)?;
            Ok((id, cred))
        }
    }
}

#[cfg(feature = "alipan-web")]
async fn fetch_oss_once(
    client: &reqwest::Client,
    initial_url: &str,
    referer: Option<&str>,
    initial_range: bool,
    max_bytes: usize,
) -> Result<Vec<u8>, (Option<u16>, String, bool)> {
    let mut with_range = initial_range;
    let mut current_url = initial_url.to_string();
    let mut hops = 0usize;
    loop {
        let req = match oss_get_with_options(client, &current_url, referer, with_range) {
            Ok(r) => r,
            Err(e) => return Err((None, e, false)),
        };
        let response = match req.send().await {
            Ok(resp) => resp,
            Err(_) => return Err((None, "Cloud download failed (network)".into(), true)),
        };
        let status = response.status();
        if status.is_redirection() {
            if hops >= 3 {
                return Err((Some(status.as_u16()), "Cloud download failed (redirect)".into(), false));
            }
            let Some(location) = response
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                return Err((
                    Some(status.as_u16()),
                    format!("Cloud download failed (HTTP {})", status.as_u16()),
                    false,
                ));
            };
            match resolve_oss_redirect(&current_url, location) {
                Ok(next) => {
                    current_url = next;
                    hops += 1;
                    continue;
                }
                Err(e) => return Err((Some(status.as_u16()), e, false)),
            }
        }
        if with_range
            && (status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE
                || status == reqwest::StatusCode::FORBIDDEN)
        {
            with_range = false;
            continue;
        }
        if !status.is_success() {
            let code_num = status.as_u16();
            let retryable = status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS;
            let err_body = bounded(response, 8 * 1024).await.unwrap_or_default();
            let msg = match extract_oss_error_code(&err_body) {
                Some(oss_code) => format!("Cloud download failed (HTTP {code_num} {oss_code})"),
                None => format!("Cloud download failed (HTTP {code_num})"),
            };
            return Err((Some(code_num), msg, retryable));
        }
        return match bounded(response, max_bytes).await {
            Ok(bytes) => Ok(bytes),
            Err(e) if e == "Cloud file is too large" => Err((None, e, false)),
            Err(_) => Err((None, "Cloud download failed (stream)".into(), true)),
        };
    }
}

#[cfg(feature = "alipan-web")]
async fn fetch_oss_bytes(
    client: &reqwest::Client,
    initial_url: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let referers = [
        Some(protocol::OSS_REFERER),
        Some(protocol::OSS_LEGACY_REFERER),
        None,
    ];
    let mut last_err = "Cloud download failed".to_string();
    for (idx, &referer) in referers.iter().enumerate() {
        for attempt in 0..2 {
            match fetch_oss_once(client, initial_url, referer, idx == 0 && attempt == 0, max_bytes).await {
                Ok(bytes) => return Ok(bytes),
                Err((Some(403), err, _)) => {
                    last_err = err;
                    break; // Try next Referer candidate.
                }
                Err((_, err, retryable)) => {
                    last_err = err;
                    if !retryable || attempt == 1 {
                        return Err(last_err);
                    }
                }
            }
        }
    }
    Err(last_err)
}

#[cfg(feature = "alipan-web")]
async fn download_bytes<R: Runtime>(
    cloud: &Cloud<R>,
    cred: WebCredential,
    file: &Value,
    max_bytes: usize,
) -> Result<(Vec<u8>, WebCredential), String> {
    let body = json!({
        "drive_id": cred.drive_id,
        "file_id": text(file, "file_id")?,
    });
    let (info, cred) = api::call(cloud, cred, protocol::DOWNLOAD_URL, body).await?;
    let bytes = fetch_oss_bytes(&cloud.client, text(&info, "url")?, max_bytes).await?;
    Ok((bytes, cred))
}

#[cfg(feature = "alipan-web")]
async fn upload_binary<R: Runtime>(
    cloud: &Cloud<R>,
    cred: WebCredential,
    parent_id: &str,
    name: &str,
    bytes: Vec<u8>,
    allow_existing: bool,
) -> Result<WebCredential, String> {
    let create_body = json!({
        "drive_id": cred.drive_id,
        "parent_file_id": parent_id,
        "name": name,
        "type": "file",
        "check_name_mode": "refuse",
        "size": bytes.len(),
        "part_info_list": [{"part_number": 1}],
    });
    let (status, body, cred) =
        api::call_raw(cloud, cred, protocol::CREATE_URL, create_body).await?;
    if status == 409 && body["code"].as_str() == Some("AlreadyExist.File") {
        return if allow_existing {
            Ok(cred)
        } else {
            Err("Cloud file already exists".into())
        };
    }
    match classify_create(status, &body)? {
        CreateOutcome::Exist => {
            if allow_existing {
                Ok(cred)
            } else {
                Err("Cloud file already exists".into())
            }
        }
        CreateOutcome::Rapid => Ok(cred),
        CreateOutcome::PreHashMatched => Err("Unexpected cloud response".into()),
        CreateOutcome::Upload {
            file_id,
            upload_id,
            url,
        } => {
            let response = oss_put(&cloud.client, &url)?
                .body(bytes)
                .send()
                .await
                .map_err(|_| "Cloud upload failed")?;
            if !response.status().is_success() {
                return Err("Cloud upload failed".into());
            }
            let complete_body = json!({
                "drive_id": cred.drive_id,
                "file_id": file_id,
                "upload_id": upload_id,
            });
            let (_done, cred) = api::call(cloud, cred, protocol::COMPLETE_URL, complete_body).await?;
            Ok(cred)
        }
    }
}

#[cfg(feature = "alipan-web")]
async fn find_app_manifest<R: Runtime>(
    cloud: &Cloud<R>,
    cred: WebCredential,
) -> Result<(Option<(String, String, vault::VaultManifest)>, WebCredential), String> {
    let (root_opt, cred) = find_child_folder(cloud, cred, "root", ROOT_FOLDER).await?;
    let Some(root_id) = root_opt else {
        return Ok((None, cred));
    };
    let (app_opt, cred) = find_child_folder(cloud, cred, &root_id, APP_FOLDER).await?;
    let Some(app_id) = app_opt else {
        return Ok((None, cred));
    };
    let (app_items, cred) = list_files(cloud, cred, &app_id).await?;
    let Some(manifest_file) = find_file_in_items(&app_items, vault::VAULT_MANIFEST_NAME)? else {
        return Ok((None, cred));
    };
    let (bytes, cred) = download_bytes(cloud, cred, &manifest_file, MANIFEST_MAX_BYTES).await?;
    let manifest = parse_manifest(&bytes)?;
    Ok((Some((root_id, app_id, manifest)), cred))
}

#[cfg(feature = "alipan-web")]
async fn require_unlocked_vault<R: Runtime>(
    cloud: &Cloud<R>,
    cred: WebCredential,
) -> Result<(vault::VaultKey, String, String, WebCredential), String> {
    let (found, cred) = find_app_manifest(cloud, cred).await?;
    let Some((root_id, app_id, manifest)) = found else {
        return Err("Set up sync encryption passphrase before syncing".into());
    };
    match cloud.load_vault_key("alipan_web", &cred.account)? {
        Some(key) if key.key_id_hex() == manifest.key_id => Ok((key, root_id, app_id, cred)),
        _ => Err("Sync encryption is locked. Enter your passphrase to unlock".into()),
    }
}

#[cfg(feature = "alipan-web")]
async fn vault_status_web<R: Runtime>(cloud: &Cloud<R>) -> Result<Value, String> {
    let Ok(cred) = cloud.web_credentials(None, None).await else {
        return Ok(json!({"state": "disconnected"}));
    };
    let (found, cred) = find_app_manifest(cloud, cred).await?;
    let Some((_root_id, _app_id, manifest)) = found else {
        return Ok(json!({"state": "uninitialized"}));
    };
    match cloud.load_vault_key("alipan_web", &cred.account)? {
        Some(key) if key.key_id_hex() == manifest.key_id => {
            Ok(json!({"state": "unlocked", "keyId": manifest.key_id}))
        }
        _ => Ok(json!({"state": "locked", "keyId": manifest.key_id})),
    }
}

#[cfg(feature = "alipan-web")]
async fn vault_setup_web<R: Runtime>(
    cloud: &Cloud<R>,
    passphrase: Option<String>,
) -> Result<Value, String> {
    let cred = cloud.web_credentials(None, None).await?;
    let (root_id, cred) = ensure_child_folder(cloud, cred, "root", ROOT_FOLDER).await?;
    let (app_id, cred) = ensure_child_folder(cloud, cred, &root_id, APP_FOLDER).await?;
    let (app_items, cred) = list_files(cloud, cred, &app_id).await?;
    if find_file_in_items(&app_items, vault::VAULT_MANIFEST_NAME)?.is_some() {
        return Err("Sync encryption is already set up. Unlock it with your passphrase.".into());
    }
    let (pass, generated) = resolve_passphrase(passphrase)?;
    let (manifest, key) = vault::create_manifest(&pass, &cred.account)?;
    let bytes = serde_json::to_vec(&manifest).map_err(|_| "Could not encode vault manifest")?;
    let cred = match upload_binary(cloud, cred, &app_id, vault::VAULT_MANIFEST_NAME, bytes, false).await {
        Ok(updated) => updated,
        Err(err) if err == "Cloud file already exists" => {
            return Err("Sync encryption is already set up. Unlock it with your passphrase.".into());
        }
        Err(err) => return Err(err),
    };
    cloud.save_vault_key("alipan_web", &cred.account, Some(&key))?;
    Ok(match generated {
        Some(code) => json!({"state": "unlocked", "keyId": manifest.key_id, "recoveryCode": code}),
        None => json!({"state": "unlocked", "keyId": manifest.key_id}),
    })
}

#[cfg(feature = "alipan-web")]
async fn vault_unlock_web<R: Runtime>(
    cloud: &Cloud<R>,
    passphrase: String,
) -> Result<Value, String> {
    let cred = cloud.web_credentials(None, None).await?;
    let (found, cred) = find_app_manifest(cloud, cred).await?;
    let Some((_root_id, _app_id, manifest)) = found else {
        return Err("Set up sync encryption first".into());
    };
    let key = vault::unlock_manifest(&manifest, &passphrase, &cred.account)?;
    cloud.save_vault_key("alipan_web", &cred.account, Some(&key))?;
    Ok(json!({"state": "unlocked", "keyId": manifest.key_id}))
}

#[cfg(feature = "alipan-web")]
async fn pull_web<R: Runtime>(cloud: &Cloud<R>, account: &str) -> Result<Value, String> {
    let cred = cloud.web_credentials(Some(account), None).await?;
    let (key, _root_id, app_id, mut cred) = require_unlocked_vault(cloud, cred).await?;

    let mut checkpoints = Vec::new();
    let mut metas = Vec::new();
    let mut ops = Vec::new();
    let mut total_files = 0usize;
    let mut total_bytes = 0usize;

    let (sync_opt, updated) = find_child_folder(cloud, cred, &app_id, SYNC_SUBFOLDER).await?;
    cred = updated;
    if let Some(sync_id) = sync_opt {
        for (subfolder, prefix, kind, dest) in [
            (CHECKPOINTS_SUBFOLDER, "cp", vault::ObjectKind::Checkpoint, &mut checkpoints),
            (META_SUBFOLDER, "meta", vault::ObjectKind::Meta, &mut metas),
            (OPS_SUBFOLDER, "op", vault::ObjectKind::Op, &mut ops),
        ] {
            let (dir_opt, updated) = find_child_folder(cloud, cred, &sync_id, subfolder).await?;
            cred = updated;
            if let Some(dir_id) = dir_opt {
                let (items, updated) = list_files(cloud, cred, &dir_id).await?;
                cred = updated;
                for (name, file) in shard_candidates(items, prefix) {
                    if total_files >= MAX_PULL_FILES {
                        return Err("Sync history requires maintenance; no data was removed".into());
                    }
                    let (enc, updated) = download_bytes(cloud, cred, &file, MAX_BYTES).await?;
                    cred = updated;
                    let plain = vault::open_payload(&key, kind, &cred.account, &name, &enc, MAX_BYTES)?;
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
            let cache = cloud.sync_cache("alipan_web", &cred.account)?;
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
                let (blobs_opt, updated) =
                    find_child_folder(cloud, cred, &app_id, BLOBS_SUBFOLDER).await?;
                cred = updated;
                let blobs_id = blobs_opt.ok_or_else(|| "Missing cloud photo attachment".to_string())?;
                let (items, updated) = list_files(cloud, cred, &blobs_id).await?;
                cred = updated;
                let blob_items = blob_items_map(items);
                for blob_id in missing {
                    let file_name = format!("{blob_id}.ldblob");
                    let file = blob_items
                        .get(&file_name)
                        .ok_or_else(|| "Missing cloud photo attachment".to_string())?;
                    let (enc, updated) = download_bytes(cloud, cred, file, MAX_BYTES).await?;
                    cred = updated;
                    let raw = vault::open_payload(
                        &key,
                        vault::ObjectKind::Blob,
                        &cred.account,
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
    let (legacy_opt, updated) = find_child_folder(cloud, cred, "root", SYNC_FOLDER).await?;
    cred = updated;
    if let Some(legacy_id) = legacy_opt {
        let (items, updated) = list_files(cloud, cred, &legacy_id).await?;
        cred = updated;
        for file in pull_candidates(items) {
            if total_files >= MAX_PULL_FILES {
                return Err("Sync history requires maintenance; no data was removed".into());
            }
            let (bytes, updated) = download_bytes(cloud, cred, &file, MAX_BYTES).await?;
            cred = updated;
            let content = verify_snapshot(text(&file, "name")?, bytes)?;
            total_files += 1;
            total_bytes += content.len();
            if total_bytes > MAX_PULL_BYTES {
                return Err("Sync history exceeds download limit".into());
            }
            snapshots.push(content);
        }
    }

    Ok(json!({"account": cred.account, "snapshots": snapshots}))
}

#[cfg(feature = "alipan-web")]
async fn push_web<R: Runtime>(
    cloud: &Cloud<R>,
    account: &str,
    hash_name: &str,
    content: &str,
) -> Result<Value, String> {
    let cred = cloud.web_credentials(Some(account), None).await?;
    let (key, _root_id, app_id, mut cred) = require_unlocked_vault(cloud, cred).await?;
    let mut state: Value = serde_json::from_str(content).map_err(|_| "Invalid sync data")?;
    let cache = cloud.sync_cache("alipan_web", &cred.account)?;

    let blobs = sharding::extract_blobs(&mut state, &key)?;
    if !blobs.is_empty() {
        let (blobs_id, updated) = ensure_child_folder(cloud, cred, &app_id, BLOBS_SUBFOLDER).await?;
        cred = updated;
        let (blob_items, updated) = list_files(cloud, cred, &blobs_id).await?;
        cred = updated;
        let mut existing_blobs = available_file_names(&blob_items, is_blob_file);
        for blob in blobs {
            let file_name = format!("{}.ldblob", blob.blob_id);
            if !existing_blobs.contains(&file_name) {
                let sealed = vault::seal_payload(
                    &key,
                    vault::ObjectKind::Blob,
                    &cred.account,
                    &file_name,
                    &blob.raw_bytes,
                    false,
                )?;
                cred = upload_binary(cloud, cred, &blobs_id, &file_name, sealed, true).await?;
                existing_blobs.insert(file_name);
            }
            let _ = cache.write_blob(&blob.blob_id, &blob.raw_bytes);
        }
    }

    let (sync_id, cred) = ensure_child_folder(cloud, cred, &app_id, SYNC_SUBFOLDER).await?;
    let (meta_dir_id, cred) = ensure_child_folder(cloud, cred, &sync_id, META_SUBFOLDER).await?;
    let (ops_dir_id, cred) = ensure_child_folder(cloud, cred, &sync_id, OPS_SUBFOLDER).await?;
    let (cp_dir_id, mut cred) =
        ensure_child_folder(cloud, cred, &sync_id, CHECKPOINTS_SUBFOLDER).await?;

    let meta_shard = sharding::build_meta_shard(&state)?;
    let meta_canon = sharding::canonical_json(&meta_shard);
    let meta_id = vault::hmac_object_id(&key, "meta", meta_canon.as_bytes());
    let meta_name = format!("meta-{meta_id}.ldbin");
    let (meta_items, updated) = list_files(cloud, cred, &meta_dir_id).await?;
    cred = updated;
    let existing_metas = available_file_names(&meta_items, |n| is_shard_file(n, "meta"));
    if !existing_metas.contains(&meta_name) {
        let sealed = vault::seal_payload(
            &key,
            vault::ObjectKind::Meta,
            &cred.account,
            &meta_name,
            meta_canon.as_bytes(),
            true,
        )?;
        cred = upload_binary(cloud, cred, &meta_dir_id, &meta_name, sealed, true).await?;
    }

    let prev = cache.read_last_pushed(&key, &cred.account);
    let (cp_items, updated) = list_files(cloud, cred, &cp_dir_id).await?;
    cred = updated;
    let existing_cps = available_file_names(&cp_items, |n| is_shard_file(n, "cp"));
    let (op_items, updated) = list_files(cloud, cred, &ops_dir_id).await?;
    cred = updated;
    let existing_ops = available_file_names(&op_items, |n| is_shard_file(n, "op"));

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
                &cred.account,
                &cp_name,
                cp_canon.as_bytes(),
                true,
            )?;
            cred = upload_binary(cloud, cred, &cp_dir_id, &cp_name, sealed, true).await?;
        }
    } else if let Some(op) = sharding::compute_delta_op(prev.as_ref(), &state)? {
        let op_canon = sharding::canonical_json(&op);
        let op_id = vault::hmac_object_id(&key, "op", op_canon.as_bytes());
        let op_name = format!("op-{op_id}.ldbin");
        if !existing_ops.contains(&op_name) {
            let sealed = vault::seal_payload(
                &key,
                vault::ObjectKind::Op,
                &cred.account,
                &op_name,
                op_canon.as_bytes(),
                true,
            )?;
            cred = upload_binary(cloud, cred, &ops_dir_id, &op_name, sealed, true).await?;
        }
    }

    let _ = cache.write_last_pushed(&key, &cred.account, &state);
    Ok(json!({"name": hash_name}))
}

#[cfg(feature = "alipan-web")]
async fn backup_push_web<R: Runtime>(
    cloud: &Cloud<R>,
    account: &str,
    content: &str,
) -> Result<Value, String> {
    let cred = cloud.web_credentials(Some(account), None).await?;
    let (key, root_id, _app_id, cred) = require_unlocked_vault(cloud, cred).await?;
    let (backups_id, cred) = ensure_child_folder(cloud, cred, &root_id, BACKUPS_FOLDER).await?;
    let file_name = backup_file_name(crate::now());
    let sealed = vault::seal_payload(
        &key,
        vault::ObjectKind::Backup,
        &cred.account,
        &file_name,
        content.as_bytes(),
        true,
    )?;
    let _cred = upload_binary(cloud, cred, &backups_id, &file_name, sealed, false).await?;
    Ok(json!({"name": file_name, "folder": format!("{ROOT_FOLDER}/{BACKUPS_FOLDER}")}))
}

#[cfg(feature = "alipan-web")]
impl<R: Runtime> CloudProvider<R> for AlipanWeb {
    fn status<'a>(&self, cloud: &'a Cloud<R>) -> CloudResult<'a, Value> {
        Box::pin(async move {
            match cloud.web_credentials(None, None).await {
                Ok(c) => Ok(json!({
                    "configured": true,
                    "connected": true,
                    "account": c.account,
                    "expiresAt": c.expires_at,
                })),
                Err(_) => Ok(json!({"configured": true, "connected": false})),
            }
        })
    }
    fn pull<'a>(&self, cloud: &'a Cloud<R>, account: &'a str) -> CloudResult<'a, Value> {
        Box::pin(pull_web(cloud, account))
    }
    fn push<'a>(
        &self,
        cloud: &'a Cloud<R>,
        account: &'a str,
        name: &'a str,
        content: &'a str,
    ) -> CloudResult<'a, Value> {
        Box::pin(push_web(cloud, account, name, content))
    }
    fn begin_auth<'a>(&self, cloud: &'a Cloud<R>) -> CloudResult<'a, Value> {
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        {
            Box::pin(login::begin(&cloud.app, cloud))
        }
        #[cfg(any(target_os = "ios", target_os = "android"))]
        {
            Box::pin(login::begin(cloud))
        }
    }
    fn poll_auth<'a>(&self, cloud: &'a Cloud<R>) -> CloudResult<'a, bool> {
        Box::pin(login::poll(cloud))
    }
    fn disconnect<'a>(&self, cloud: &'a Cloud<R>) -> CloudResult<'a, ()> {
        Box::pin(login::disconnect(cloud))
    }
    fn vault_status<'a>(&self, cloud: &'a Cloud<R>) -> CloudResult<'a, Value> {
        Box::pin(vault_status_web(cloud))
    }
    fn vault_setup<'a>(&self, cloud: &'a Cloud<R>, passphrase: Option<String>) -> CloudResult<'a, Value> {
        Box::pin(vault_setup_web(cloud, passphrase))
    }
    fn vault_unlock<'a>(&self, cloud: &'a Cloud<R>, passphrase: String) -> CloudResult<'a, Value> {
        Box::pin(vault_unlock_web(cloud, passphrase))
    }
    fn backup_push<'a>(&self, cloud: &'a Cloud<R>, account: &'a str, content: &'a str) -> CloudResult<'a, Value> {
        Box::pin(backup_push_web(cloud, account, content))
    }
}

#[cfg(all(test, not(feature = "alipan-web")))]
mod tests {
    use super::*;

    #[test]
    fn disabled_build_reports_unconfigured() {
        assert_eq!(disabled_status(), json!({"configured": false, "connected": false}));
    }
}

#[cfg(all(test, feature = "alipan-web"))]
mod tests {
    use super::*;
    use crate::alipan_web::{api, protocol, session, WebCredential};

    #[test]
    fn object_storage_requests_carry_no_credentials() {
        let req = oss_get(
            &reqwest::Client::new(),
            "https://cn-beijing-data.aliyundrive.net/x?sig=1",
        )
        .unwrap()
        .build()
        .unwrap();
        assert_eq!(req.method(), reqwest::Method::GET);
        assert_eq!(req.headers()["referer"], protocol::OSS_REFERER);
        assert_eq!(req.headers()["range"], format!("bytes=0-{MAX_BYTES}"));
        for h in ["authorization", "cookie", "x-signature", "x-device-id"] {
            assert!(!req.headers().contains_key(h), "unexpected header {h}");
        }
        assert!(oss_get(&reqwest::Client::new(), "https://evil.test/x").is_err());
        assert!(oss_get(&reqwest::Client::new(), "https://127.0.0.1/x").is_err());
        assert!(oss_get(
            &reqwest::Client::new(),
            "https://bj29.cn-beijing.data.alicloudccp.com/x?sig=1"
        )
        .is_ok());
    }

    #[test]
    fn oss_redirects_stay_within_allowlisted_hosts() {
        assert_eq!(
            resolve_oss_redirect(
                "https://cn-beijing-data.aliyundrive.net/a?sig=1",
                "https://bj29.cn-beijing.data.alicloudccp.com/b?sig=2"
            )
            .unwrap(),
            "https://bj29.cn-beijing.data.alicloudccp.com/b?sig=2"
        );
        assert_eq!(
            resolve_oss_redirect(
                "https://cn-beijing-data.aliyundrive.net/dir/a?sig=1",
                "/other/b?sig=2"
            )
            .unwrap(),
            "https://cn-beijing-data.aliyundrive.net/other/b?sig=2"
        );
        assert!(resolve_oss_redirect(
            "https://cn-beijing-data.aliyundrive.net/a?sig=1",
            "https://evil.test/steal"
        )
        .is_err());
        assert!(resolve_oss_redirect(
            "https://cn-beijing-data.aliyundrive.net/a?sig=1",
            "http://bj29.cn-beijing.data.alicloudccp.com/b"
        )
        .is_err());
    }

    #[test]
    fn extracts_safe_oss_error_code_only() {
        let xml = b"<?xml version=\"1.0\"?><Error><Code>SignatureDoesNotMatch</Code><Message>secret</Message></Error>";
        assert_eq!(
            extract_oss_error_code(xml).as_deref(),
            Some("SignatureDoesNotMatch")
        );
        let bad = b"<Error><Code>has spaces or https://leak</Code></Error>";
        assert_eq!(extract_oss_error_code(bad), None);
    }

    #[test]
    fn object_storage_put_carries_no_credentials() {
        let req = oss_put(
            &reqwest::Client::new(),
            "https://cn-beijing-data.aliyundrive.net/upload?sig=1",
        )
        .unwrap()
        .body(vec![1u8, 2, 3, 4])
        .build()
        .unwrap();
        assert_eq!(req.method(), reqwest::Method::PUT);
        assert_eq!(req.headers()["referer"], protocol::OSS_REFERER);
        for h in [
            "authorization",
            "cookie",
            "x-signature",
            "x-device-id",
            "content-type",
        ] {
            assert!(!req.headers().contains_key(h), "unexpected header {h}");
        }
        assert!(oss_put(&reqwest::Client::new(), "https://evil.test/x").is_err());
        assert!(oss_put(&reqwest::Client::new(), "https://[::1]/x").is_err());
    }

    #[test]
    fn create_response_detects_rapid_upload_and_prehash_match() {
        assert_eq!(
            classify_create(409, &json!({"code": protocol::PRE_HASH_MATCHED_CODE})).unwrap(),
            CreateOutcome::PreHashMatched
        );
        assert_eq!(
            classify_create(201, &json!({"exist": true, "file_id": "f1"})).unwrap(),
            CreateOutcome::Exist
        );
        assert_eq!(
            classify_create(201, &json!({"rapid_upload": true, "file_id": "f1"})).unwrap(),
            CreateOutcome::Rapid
        );
        assert_eq!(
            classify_create(
                201,
                &json!({
                    "rapid_upload": false,
                    "file_id": "f1",
                    "upload_id": "u1",
                    "part_info_list": [{"part_number": 1, "upload_url": "https://cn-beijing-data.aliyundrive.net/up?sig=1"}]
                })
            )
            .unwrap(),
            CreateOutcome::Upload {
                file_id: "f1".into(),
                upload_id: "u1".into(),
                url: "https://cn-beijing-data.aliyundrive.net/up?sig=1".into(),
            }
        );
        assert_eq!(
            classify_create(401, &json!({"code": "AccessTokenInvalid"})).unwrap_err(),
            session::SESSION_EXPIRED
        );
        assert_eq!(
            classify_create(409, &json!({"code": "AlreadyExist.File"})).unwrap_err(),
            "Cloud request failed (409)"
        );
        assert!(classify_create(201, &json!({"rapid_upload": false, "file_id": "f1"})).is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn pull_rejects_account_mismatch() {
        let lock = Mutex::new(());
        let stored = WebCredential {
            access_token: "a1".into(),
            refresh_token: "r1".into(),
            expires_at: 9_999_999,
            account: "u1".into(),
            drive_id: "d1".into(),
            device_id: "dev1".into(),
            signing_key: Some(api::new_signing_key()),
            cookies: vec![],
            sync_folder_id: None,
        };
        let err = session::fresh_credential(
            &lock,
            || Ok(Some(stored.clone())),
            |_| panic!("save should not be called"),
            |_| async move { panic!("refresh should not be called") },
            Some("other"),
            None,
            1_000,
        )
        .await
        .err()
        .expect("account mismatch should fail");
        assert!(
            err.contains("Cloud account changed"),
            "unexpected error: {err}"
        );
    }
}
