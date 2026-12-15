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
}

#[cfg(feature = "alipan-web")]
use reqwest::header::REFERER;
#[cfg(feature = "alipan-web")]
use crate::alipan::{paginate, pull_candidates, signed_url, snapshot_name, verify_snapshot, SYNC_FOLDER};
#[cfg(feature = "alipan-web")]
use crate::alipan_web::{api, hashing, login, protocol, WebCredential};

#[cfg(feature = "alipan-web")]
pub(crate) fn oss_get(
    client: &reqwest::Client,
    url: &str,
) -> Result<reqwest::RequestBuilder, String> {
    let address = signed_url(url, protocol::WEB_OSS_SUFFIXES)?;
    // Never forward session credentials to a signed object-storage URL.
    Ok(client
        .get(address)
        .header(REFERER, protocol::OSS_REFERER)
        .header("Range", format!("bytes=0-{MAX_BYTES}")))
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
async fn ensure_folder<R: Runtime>(
    cloud: &Cloud<R>,
    cred: WebCredential,
) -> Result<(String, WebCredential), String> {
    let find = |items: Vec<Value>| -> Result<Option<String>, String> {
        let matching: Vec<_> = items
            .into_iter()
            .filter(|item| item["name"] == SYNC_FOLDER && item["type"] == "folder")
            .collect();
        if matching.len() > 1 {
            return Err("Multiple Little days sync folders found".into());
        }
        matching
            .first()
            .map(|v| text(v, "file_id").map(str::to_owned))
            .transpose()
    };

    let (items, mut cred) = list_files(cloud, cred, "root").await?;
    let folder_id = if let Some(id) = find(items)? {
        id
    } else {
        let body = json!({
            "drive_id": cred.drive_id,
            "parent_file_id": "root",
            "name": SYNC_FOLDER,
            "type": "folder",
            "check_name_mode": "refuse",
        });
        match api::call(cloud, cred.clone(), protocol::CREATE_URL, body).await {
            Ok((created, updated)) => {
                cred = updated;
                text(&created, "file_id")?.to_owned()
            }
            Err(error) => {
                let (retry_items, updated) = list_files(cloud, cred, "root").await?;
                cred = updated;
                find(retry_items)?.ok_or(error)?
            }
        }
    };

    if cred.sync_folder_id.as_deref() != Some(folder_id.as_str()) {
        let _guard = cloud.web_session.lock().await;
        if let Some(mut stored) = cloud.load_web_credential()? {
            if stored.account == cred.account {
                stored.sync_folder_id = Some(folder_id.clone());
                cloud.save_web_credential(Some(&stored))?;
            }
        }
        cred.sync_folder_id = Some(folder_id.clone());
    }

    Ok((folder_id, cred))
}

#[cfg(feature = "alipan-web")]
async fn download_file<R: Runtime>(
    cloud: &Cloud<R>,
    cred: WebCredential,
    file: &Value,
) -> Result<(String, WebCredential), String> {
    let body = json!({
        "drive_id": cred.drive_id,
        "file_id": text(file, "file_id")?,
    });
    let (info, cred) = api::call(cloud, cred, protocol::DOWNLOAD_URL, body).await?;
    let response = oss_get(&cloud.client, text(&info, "url")?)?
        .send()
        .await
        .map_err(|_| "Cloud download failed")?;
    if !response.status().is_success() {
        return Err("Cloud download failed".into());
    }
    let bytes = bounded(response, MAX_BYTES).await?;
    let content = verify_snapshot(text(file, "name")?, bytes)?;
    Ok((content, cred))
}

#[cfg(feature = "alipan-web")]
async fn pull_web<R: Runtime>(cloud: &Cloud<R>, account: &str) -> Result<Value, String> {
    let cred = cloud.web_credentials(Some(account), None).await?;
    let (folder_id, cred) = ensure_folder(cloud, cred).await?;
    let (items, mut cred) = list_files(cloud, cred, &folder_id).await?;
    let files = pull_candidates(items);
    let mut snapshots = Vec::new();
    let mut total = 0usize;
    for file in files {
        if snapshots.len() >= 1000 {
            return Err("Sync history requires maintenance; no data was removed".into());
        }
        let (content, updated) = download_file(cloud, cred, &file).await?;
        cred = updated;
        total += content.len();
        if total > 100 * 1024 * 1024 {
            return Err("Sync history exceeds download limit".into());
        }
        snapshots.push(content);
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
    let (folder_id, cred) = ensure_folder(cloud, cred).await?;
    let hash = &hash_name[..64];
    let (items, mut cred) = list_files(cloud, cred, &folder_id).await?;
    for file in items {
        if file["name"]
            .as_str()
            .is_some_and(|n| snapshot_name(n) && n.starts_with(hash))
            && file["status"].as_str().is_none_or(|s| s == "available")
        {
            let (existing, updated) = download_file(cloud, cred, &file).await?;
            cred = updated;
            if existing == content {
                return Ok(json!({"name": hash_name}));
            }
        }
    }

    let file_name = format!("{hash}-{}.json", uuid::Uuid::new_v4());
    let create_pre = json!({
        "drive_id": cred.drive_id,
        "parent_file_id": folder_id,
        "name": file_name,
        "type": "file",
        "check_name_mode": "refuse",
        "size": content.len(),
        "part_info_list": [{"part_number": 1}],
        "pre_hash": hashing::pre_hash(content.as_bytes()),
    });
    let (status, body, mut cred) =
        api::call_raw(cloud, cred, protocol::CREATE_URL, create_pre).await?;
    let outcome = match classify_create(status, &body)? {
        CreateOutcome::PreHashMatched => {
            let create_rapid = json!({
                "drive_id": cred.drive_id,
                "parent_file_id": folder_id,
                "name": file_name,
                "type": "file",
                "check_name_mode": "refuse",
                "size": content.len(),
                "part_info_list": [{"part_number": 1}],
                "content_hash": hashing::content_hash(content.as_bytes()),
                "content_hash_name": "sha1",
                "proof_code": hashing::proof_code(&cred.access_token, content.as_bytes()),
                "proof_version": protocol::PROOF_VERSION,
            });
            let (status, body, updated) =
                api::call_raw(cloud, cred, protocol::CREATE_URL, create_rapid).await?;
            cred = updated;
            classify_create(status, &body)?
        }
        other => other,
    };

    match outcome {
        CreateOutcome::Rapid => Ok(json!({"name": hash_name})),
        CreateOutcome::PreHashMatched => Err("Unexpected cloud response".into()),
        CreateOutcome::Upload {
            file_id,
            upload_id,
            url,
        } => {
            let response = oss_put(&cloud.client, &url)?
                .body(content.to_owned())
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
            api::call(cloud, cred, protocol::COMPLETE_URL, complete_body).await?;
            Ok(json!({"name": hash_name}))
        }
    }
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
    }

    #[test]
    fn object_storage_put_carries_no_credentials() {
        let req = oss_put(
            &reqwest::Client::new(),
            "https://cn-beijing-data.aliyundrive.net/upload?sig=1",
        )
        .unwrap()
        .build()
        .unwrap();
        assert_eq!(req.method(), reqwest::Method::PUT);
        assert_eq!(req.headers()["referer"], protocol::OSS_REFERER);
        for h in ["authorization", "cookie", "x-signature", "x-device-id"] {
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
