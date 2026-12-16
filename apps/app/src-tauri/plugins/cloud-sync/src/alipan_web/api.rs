use k256::ecdsa::SigningKey;
use reqwest::header::{HeaderValue, AUTHORIZATION, CONTENT_TYPE, COOKIE, ORIGIN, REFERER};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::Runtime;

use crate::Cloud;

use super::{
    protocol,
    session::{RefreshError, Refreshed, SESSION_EXPIRED},
    WebCredential,
};

const MAX_CONTROL_BYTES: usize = 2 * 1024 * 1024;

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err("Invalid hex encoding".into()),
    }
}

fn hex_decode(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err("Invalid hex encoding".into());
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let hi = hex_nibble(chunk[0])?;
        let lo = hex_nibble(chunk[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn parse_signing_key(signing_key_hex: &str) -> Result<SigningKey, String> {
    let bytes = hex_decode(signing_key_hex).map_err(|_| "Invalid device signing key")?;
    SigningKey::from_slice(&bytes).map_err(|_| "Invalid device signing key".into())
}

fn has_control_chars(value: &str) -> bool {
    value.chars().any(char::is_control)
}

fn cookie_header(c: &WebCredential) -> Option<HeaderValue> {
    let mut pairs = Vec::new();
    for cookie in &c.cookies {
        if !protocol::COOKIE_NAMES.contains(&cookie.name.as_str()) {
            continue;
        }
        if cookie.name.is_empty()
            || has_control_chars(&cookie.name)
            || has_control_chars(&cookie.value)
            || cookie.name.contains(';')
            || cookie.name.contains('=')
            || cookie.name.chars().any(char::is_whitespace)
            || cookie.value.contains(';')
        {
            continue;
        }
        let pair = format!("{}={}", cookie.name, cookie.value);
        if HeaderValue::from_str(&pair).is_ok() {
            pairs.push(pair);
        }
    }
    if pairs.is_empty() {
        None
    } else {
        HeaderValue::from_str(&pairs.join("; ")).ok()
    }
}

pub(crate) fn new_signing_key() -> String {
    let key = SigningKey::random(&mut k256::elliptic_curve::rand_core::OsRng);
    hex_encode(&key.to_bytes())
}

pub(crate) fn public_key_hex(signing_key_hex: &str) -> Result<String, String> {
    let key = parse_signing_key(signing_key_hex)?;
    let point = key.verifying_key().to_encoded_point(false);
    Ok(hex_encode(point.as_bytes()))
}

pub(crate) fn sign(c: &WebCredential, nonce: u64) -> Result<String, String> {
    let key_hex = c
        .signing_key
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing device signing key".to_string())?;
    let key = parse_signing_key(key_hex)?;
    let msg = format!(
        "{}:{}:{}:{nonce}",
        protocol::SIGN_APP_ID,
        c.device_id,
        c.account
    );
    let digest = Sha256::digest(msg.as_bytes());
    let (sig, rec_id) = key
        .sign_prehash_recoverable(&digest)
        .map_err(|_| "Could not sign cloud request".to_string())?;
    let mut out = [0u8; 65];
    out[..64].copy_from_slice(&sig.to_bytes());
    out[64] = rec_id.to_byte();
    Ok(hex_encode(&out))
}

pub(crate) fn authed(
    client: &reqwest::Client,
    c: &WebCredential,
    url: &str,
    body: &Value,
) -> Result<reqwest::RequestBuilder, String> {
    let parsed_url = protocol::api_url(url)?;
    if c.access_token.is_empty() || has_control_chars(&c.access_token) {
        return Err("Invalid session token".into());
    }
    if c.device_id.is_empty() || has_control_chars(&c.device_id) {
        return Err("Invalid device identifier".into());
    }
    let auth = HeaderValue::from_str(&format!("Bearer {}", c.access_token))
        .map_err(|_| "Invalid session token".to_string())?;
    let device_id = HeaderValue::from_str(&c.device_id)
        .map_err(|_| "Invalid device identifier".to_string())?;
    let signature = sign(c, 0)?;
    let sig_header = HeaderValue::from_str(&signature)
        .map_err(|_| "Could not sign cloud request".to_string())?;

    let mut req = client
        .post(parsed_url)
        .header(AUTHORIZATION, auth)
        .header("x-device-id", device_id)
        .header("x-signature", sig_header)
        .header(REFERER, HeaderValue::from_static(protocol::OSS_REFERER))
        .header(ORIGIN, HeaderValue::from_static("https://www.alipan.com"))
        .header(CONTENT_TYPE, HeaderValue::from_static("application/json"));

    if let Some(cookie) = cookie_header(c) {
        req = req.header(COOKIE, cookie);
    }

    Ok(req.json(body))
}

pub(crate) fn map_status(status: u16, _body: &[u8]) -> String {
    if status == 401 {
        SESSION_EXPIRED.to_string()
    } else {
        format!("Cloud request failed ({status})")
    }
}

pub(crate) fn parse_user_info(body: &Value) -> Result<(String, String), String> {
    let account = crate::text(body, "user_id")?.to_owned();
    let drive_id = body["backup_drive_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| body["default_drive_id"].as_str().filter(|s| !s.is_empty()))
        .ok_or_else(|| "Missing cloud field: default_drive_id".to_string())?
        .to_owned();
    Ok((account, drive_id))
}

pub(crate) fn classify_refresh(status: u16, body: &Value) -> RefreshError {
    if (status == 400 || status == 401)
        && body["code"]
            .as_str()
            .is_some_and(|code| protocol::REFRESH_REVOKED_CODES.contains(&code))
    {
        RefreshError::Revoked
    } else {
        RefreshError::Transient("Cloud network request failed".into())
    }
}

pub(crate) async fn refresh<R: Runtime>(
    cloud: &Cloud<R>,
    c: WebCredential,
) -> Result<Refreshed, RefreshError> {
    let url = protocol::api_url(protocol::REFRESH_URL).map_err(RefreshError::Transient)?;
    let response = cloud
        .client
        .post(url)
        .json(&json!({
            "grant_type": "refresh_token",
            "refresh_token": c.refresh_token,
        }))
        .send()
        .await
        .map_err(|_| RefreshError::Transient("Cloud network request failed".into()))?;

    let status = response.status();
    let bytes = crate::bounded(response, MAX_CONTROL_BYTES)
        .await
        .map_err(|_| RefreshError::Transient("Cloud network request failed".into()))?;

    if !status.is_success() {
        let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        return Err(classify_refresh(status.as_u16(), &parsed));
    }

    let parsed: Value = serde_json::from_slice(&bytes)
        .map_err(|_| RefreshError::Transient("Invalid cloud response".into()))?;

    let access_token = parsed["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| RefreshError::Transient("Invalid cloud response".into()))?
        .to_owned();
    let refresh_token = parsed["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| RefreshError::Transient("Invalid cloud response".into()))?
        .to_owned();
    let expires_in = parsed["expires_in"]
        .as_u64()
        .filter(|&v| v > 0)
        .ok_or_else(|| RefreshError::Transient("Invalid cloud response".into()))?;

    Ok(Refreshed {
        access_token,
        refresh_token,
        expires_in,
    })
}

pub(crate) async fn create_session<R: Runtime>(
    cloud: &Cloud<R>,
    c: &WebCredential,
) -> Result<(), String> {
    let key_hex = c
        .signing_key
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing device signing key".to_string())?;
    let pub_key = public_key_hex(key_hex)?;
    let body = json!({
        "deviceName": "Chrome",
        "modelName": "Mac OS X",
        "pubKey": pub_key,
    });
    let response = authed(&cloud.client, c, protocol::CREATE_SESSION_URL, &body)?
        .send()
        .await
        .map_err(|_| "Cloud network request failed".to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(map_status(status.as_u16(), &[]));
    }
    Ok(())
}

pub(crate) async fn user_info<R: Runtime>(
    cloud: &Cloud<R>,
    c: &WebCredential,
) -> Result<(String, String), String> {
    let response = authed(&cloud.client, c, protocol::USER_URL, &json!({}))?
        .send()
        .await
        .map_err(|_| "Cloud network request failed".to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(map_status(status.as_u16(), &[]));
    }
    let bytes = crate::bounded(response, MAX_CONTROL_BYTES).await?;
    let parsed: Value =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid cloud response".to_string())?;
    parse_user_info(&parsed)
}

pub(crate) async fn call_raw<R: Runtime>(
    cloud: &Cloud<R>,
    c: WebCredential,
    url: &str,
    body: Value,
) -> Result<(u16, Value, WebCredential), String> {
    let can_retry_eof = matches!(url, protocol::LIST_URL | protocol::DOWNLOAD_URL);
    let (status, bytes, active_cred) = {
        let mut active_cred = c;
        let mut attempt = 0u8;
        loop {
            let send_res = authed(&cloud.client, &active_cred, url, &body)?
                .send()
                .await;
            let mut response = match send_res {
                Ok(resp) => resp,
                Err(_) if can_retry_eof && attempt == 0 => {
                    attempt += 1;
                    continue;
                }
                Err(_) => return Err("Cloud network request failed".to_string()),
            };

            if response.status().as_u16() == 401 {
                let rotated = cloud
                    .web_credentials(Some(&active_cred.account), Some(&active_cred.access_token))
                    .await?;
                response = authed(&cloud.client, &rotated, url, &body)?
                    .send()
                    .await
                    .map_err(|_| "Cloud network request failed".to_string())?;
                active_cred = rotated;
                if response.status().as_u16() == 401 {
                    return Err(SESSION_EXPIRED.into());
                }
            }

            let status = response.status().as_u16();
            match crate::bounded(response, MAX_CONTROL_BYTES).await {
                Ok(bytes) => break (status, bytes, active_cred),
                Err(err) if err == "Cloud file is too large" => return Err(err),
                Err(_) if can_retry_eof && attempt == 0 => {
                    attempt += 1;
                    continue;
                }
                Err(_) => return Err("Cloud network request failed".to_string()),
            }
        }
    };
    let value = if (200..300).contains(&status) {
        if bytes.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&bytes).map_err(|_| "Invalid cloud response".to_string())?
        }
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };

    Ok((status, value, active_cred))
}

pub(crate) async fn call<R: Runtime>(
    cloud: &Cloud<R>,
    c: WebCredential,
    url: &str,
    body: Value,
) -> Result<(Value, WebCredential), String> {
    let (status, value, active_cred) = call_raw(cloud, c, url, body).await?;
    if !(200..300).contains(&status) {
        return Err(map_status(status, &[]));
    }
    Ok((value, active_cred))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alipan_web::StoredCookie;
    use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};

    fn cred() -> WebCredential {
        WebCredential {
            access_token: "a1".into(),
            refresh_token: "r1".into(),
            expires_at: 9_999_999,
            account: "u1".into(),
            drive_id: "d1".into(),
            device_id: "dev1".into(),
            signing_key: Some(new_signing_key()),
            cookies: vec![
                StoredCookie {
                    name: "cna".into(),
                    value: "cookie-cna".into(),
                    domain: ".alipan.com".into(),
                },
                StoredCookie {
                    name: "evil_cookie".into(),
                    value: "secret".into(),
                    domain: ".alipan.com".into(),
                },
                StoredCookie {
                    name: "ctoken".into(),
                    value: "bad\r\nInjected: 1".into(),
                    domain: ".alipan.com".into(),
                },
                StoredCookie {
                    name: "SESSIONID".into(),
                    value: "bad;other=1".into(),
                    domain: ".alipan.com".into(),
                },
            ],
            sync_folder_id: None,
        }
    }

    #[test]
    fn authed_request_carries_session_headers_only_for_api_hosts() {
        let c = cred();
        let req = authed(&reqwest::Client::new(), &c, protocol::LIST_URL, &json!({}))
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(req.headers()["authorization"], "Bearer a1");
        assert_eq!(req.headers()["x-device-id"], "dev1");
        assert!(req.headers().contains_key("x-signature"));
        assert_eq!(req.headers()["content-type"], "application/json");
        assert_eq!(req.headers()["cookie"], "cna=cookie-cna");

        assert!(authed(
            &reqwest::Client::new(),
            &c,
            "https://evil.test/x",
            &json!({})
        )
        .is_err());

        let mut bad_token = c.clone();
        bad_token.access_token = "a1\r\nX-Evil: 1".into();
        assert!(authed(
            &reqwest::Client::new(),
            &bad_token,
            protocol::LIST_URL,
            &json!({})
        )
        .is_err());

        let mut bad_device = c.clone();
        bad_device.device_id = "dev1\n".into();
        assert!(authed(
            &reqwest::Client::new(),
            &bad_device,
            protocol::LIST_URL,
            &json!({})
        )
        .is_err());
    }

    #[test]
    fn signature_verifies_with_public_key() {
        let key_hex = new_signing_key();
        assert_eq!(key_hex.len(), 64);

        let pub_hex = public_key_hex(&key_hex).unwrap();
        assert_eq!(pub_hex.len(), 130);
        assert!(pub_hex.starts_with("04"));

        let mut c = cred();
        c.signing_key = Some(key_hex);

        let sig_hex = sign(&c, 0).unwrap();
        assert_eq!(sig_hex.len(), 130);

        let sig_bytes = hex_decode(&sig_hex).unwrap();
        assert_eq!(sig_bytes.len(), 65);

        let signature = Signature::from_slice(&sig_bytes[..64]).unwrap();
        let rec_id = RecoveryId::from_byte(sig_bytes[64]).unwrap();

        let msg = format!(
            "{}:{}:{}:0",
            protocol::SIGN_APP_ID,
            c.device_id,
            c.account
        );
        let digest = Sha256::digest(msg.as_bytes());

        let recovered = VerifyingKey::recover_from_prehash(&digest, &signature, rec_id).unwrap();
        let expected_pub = VerifyingKey::from_sec1_bytes(&hex_decode(&pub_hex).unwrap()).unwrap();
        assert_eq!(recovered, expected_pub);
    }

    #[test]
    fn signature_is_rejected_without_key() {
        let mut c = cred();
        c.signing_key = None;
        assert!(sign(&c, 0).is_err());

        c.signing_key = Some("not-hex".into());
        assert!(sign(&c, 0).is_err());
    }

    #[test]
    fn error_messages_never_echo_tokens() {
        let body = b"{\"error\":\"token a1 failed at https://api.alipan.com/secret\"}";
        let err_401 = map_status(401, body);
        assert_eq!(err_401, SESSION_EXPIRED);
        assert!(!err_401.contains("a1"));
        assert!(!err_401.contains("http"));

        let err_500 = map_status(500, body);
        assert_eq!(err_500, "Cloud request failed (500)");
        assert!(!err_500.contains("a1"));
        assert!(!err_500.contains("http"));
    }

    #[test]
    fn user_info_prefers_backup_drive() {
        let sample = json!({
            "user_id": "u1",
            "default_drive_id": "default-drive",
            "backup_drive_id": "backup-drive",
        });
        assert_eq!(
            parse_user_info(&sample).unwrap(),
            ("u1".to_string(), "backup-drive".to_string())
        );

        let fallback = json!({
            "user_id": "u1",
            "default_drive_id": "default-drive",
            "backup_drive_id": "",
        });
        assert_eq!(
            parse_user_info(&fallback).unwrap(),
            ("u1".to_string(), "default-drive".to_string())
        );

        let missing_drive = json!({
            "user_id": "u1",
        });
        assert!(parse_user_info(&missing_drive).is_err());

        let missing_user = json!({
            "default_drive_id": "default-drive",
        });
        assert!(parse_user_info(&missing_user).is_err());
    }

    #[test]
    fn refresh_classifies_revocation() {
        let revoked_code = protocol::REFRESH_REVOKED_CODES[0];
        assert_eq!(
            classify_refresh(400, &json!({ "code": revoked_code })),
            RefreshError::Revoked
        );
        assert_eq!(
            classify_refresh(401, &json!({ "code": "RefreshTokenExpired" })),
            RefreshError::Revoked
        );
        assert_eq!(
            classify_refresh(400, &json!({ "code": "SomeUnknownError" })),
            RefreshError::Transient("Cloud network request failed".into())
        );
        assert_eq!(
            classify_refresh(500, &json!({ "code": revoked_code })),
            RefreshError::Transient("Cloud network request failed".into())
        );
        assert_eq!(
            classify_refresh(503, &json!({})),
            RefreshError::Transient("Cloud network request failed".into())
        );
    }
}
