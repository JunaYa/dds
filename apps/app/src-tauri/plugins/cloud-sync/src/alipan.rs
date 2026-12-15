use super::*;

pub(crate) const SYNC_FOLDER: &str = "Little-days-sync-v1";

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
    async fn folder(&self, token: &Credential) -> Result<String, String> {
        let find = |items: Vec<Value>| -> Result<Option<String>, String> {
            let matching: Vec<_> = items.into_iter().filter(|item| item["name"] == SYNC_FOLDER && item["type"] == "folder").collect();
            if matching.len() > 1 { return Err("Multiple Little days sync folders found".into()); }
            matching.first().map(|v| text(v,"file_id").map(str::to_owned)).transpose()
        };
        if let Some(id) = find(self.files(token,&token.parent).await?)? { return Ok(id); }
        let created = self.api(token,"/adrive/v1.0/openFile/create",json!({"drive_id":token.drive,"parent_file_id":token.parent,"name":SYNC_FOLDER,"type":"folder","check_name_mode":"refuse"})).await;
        match created {
            Ok(v) => Ok(text(&v,"file_id")?.into()),
            Err(error) => find(self.files(token,&token.parent).await?)?.ok_or(error),
        }
    }
    async fn download(&self, token: &Credential, file: &Value) -> Result<String, String> {
        let url = self.api(token,"/adrive/v1.0/openFile/getDownloadUrl",json!({"drive_id":token.drive,"file_id":text(file,"file_id")?})).await?;
        let address = signed_url(text(&url,"url")?, ALIPAN_OSS_SUFFIXES)?;
        // Never forward OAuth credentials to a signed object-storage URL.
        let response = self.client.get(address).header("Range",format!("bytes=0-{}",MAX_BYTES)).send().await.map_err(|_| "Cloud download failed")?;
        if !response.status().is_success() { return Err("Cloud download failed".into()); }
        let bytes = bounded(response,MAX_BYTES).await?;
        verify_snapshot(text(file, "name")?, bytes)
    }
    pub(super) async fn ali_pull(&self, token: &Credential) -> Result<Value, String> {
        let folder = self.folder(token).await?;
        let files = pull_candidates(self.files(token, &folder).await?);
        let mut snapshots = Vec::new();
        let mut total = 0;
        for file in files {
            if snapshots.len() >= 1000 { return Err("Sync history requires maintenance; no data was removed".into()); }
            let content = self.download(token,&file).await?;
            total += content.len();
            if total > 100 * 1024 * 1024 { return Err("Sync history exceeds download limit".into()); }
            snapshots.push(content);
        }
        Ok(json!({"account":token.account,"snapshots":snapshots}))
    }
    pub(super) async fn ali_push(&self, token: &Credential, hash_name: &str, content: &str) -> Result<(), String> {
        let folder = self.folder(token).await?;
        let hash = &hash_name[..64];
        for file in self.files(token,&folder).await? {
            if file["name"].as_str().is_some_and(|n| snapshot_name(n) && n.starts_with(hash)) && file["status"].as_str().is_none_or(|s| s == "available") {
                if self.download(token,&file).await? == content { return Ok(()); }
            }
        }
        let name = format!("{hash}-{}.json",uuid::Uuid::new_v4());
        let created = self.api(token,"/adrive/v1.0/openFile/create",json!({"drive_id":token.drive,"parent_file_id":folder,"name":name,"type":"file","check_name_mode":"refuse","size":content.len(),"part_info_list":[{"part_number":1}]})).await?;
        let url = signed_url(text(&created["part_info_list"][0],"upload_url")?, ALIPAN_OSS_SUFFIXES)?;
        let response = self.client.put(url).body(content.to_owned()).send().await.map_err(|_| "Cloud upload failed")?;
        if !response.status().is_success() { return Err("Cloud upload failed".into()); }
        self.api(token,"/adrive/v1.0/openFile/complete",json!({"drive_id":token.drive,"file_id":text(&created,"file_id")?,"upload_id":text(&created,"upload_id")?})).await?;
        Ok(())
    }
}
pub(crate) fn snapshot_name(name: &str) -> bool {
    name.len() == 106 && name.as_bytes()[..64].iter().all(u8::is_ascii_hexdigit) && name.as_bytes()[64] == b'-' && name.ends_with(".json") && uuid::Uuid::parse_str(&name[65..101]).is_ok()
}
pub(crate) const ALIPAN_OSS_SUFFIXES: &[&str] = &[".aliyuncs.com", ".alipan.com", ".aliyundrive.com"];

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
}
