use std::future::Future;

use serde_json::{json, Value};
use tauri::Runtime;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use tauri::{AppHandle, Manager};

use crate::Cloud;

use super::{
    api, parse_payload, protocol,
    session::{RefreshError, SESSION_EXPIRED},
    LoginPayload, WebCredential, WebLoginState,
};

pub(crate) const LOGIN_WINDOW_LABEL: &str = "alipan-web-login";
pub(crate) const LOGIN_TIMEOUT_SECS: u64 = 600;
pub(crate) const MAX_CALLBACK_FRAGMENT_BYTES: usize = 16 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Nav {
    Allow,
    Deny,
    Callback(String),
}

pub(crate) const INIT_SCRIPT: &str = r#"(function () {
  var hosts = ["www.alipan.com", "alipan.com", "www.aliyundrive.com"];
  if (hosts.indexOf(window.location.hostname) === -1) return;
  if (window.__vitaAlipanLoginPolling) return;
  window.__vitaAlipanLoginPolling = true;
  var required = ["access_token", "refresh_token", "user_id", "default_drive_id"];
  var allowed = [
    "access_token",
    "refresh_token",
    "user_id",
    "default_drive_id",
    "device_id",
    "expire_time"
  ];
  var done = false;
  var timer = null;
  function check() {
    if (done) return;
    try {
      var raw = window.localStorage.getItem("token");
      if (!raw) return;
      var parsed = JSON.parse(raw);
      if (!parsed || typeof parsed !== "object") return;
      for (var i = 0; i < required.length; i++) {
        var rk = required[i];
        if (typeof parsed[rk] !== "string" || !parsed[rk]) return;
      }
      var token = {};
      for (var j = 0; j < allowed.length; j++) {
        var ak = allowed[j];
        if (typeof parsed[ak] === "string" && parsed[ak]) {
          token[ak] = parsed[ak];
        }
      }
      done = true;
      if (timer !== null) {
        window.clearInterval(timer);
        timer = null;
      }
      window.location.replace(
        "https://alipan-web-callback.invalid/#" +
          encodeURIComponent(JSON.stringify({ token: token }))
      );
    } catch (_e) {}
  }
  timer = window.setInterval(check, 1000);
  check();
})();"#;

pub(crate) struct Pending {
    pub(crate) id: uuid::Uuid,
    pub(crate) expires: u64,
    pub(crate) state: WebLoginState,
}

pub(crate) fn classify(url: &reqwest::Url) -> Nav {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Nav::Deny;
    }
    let Some(host) = url.host_str() else {
        return Nav::Deny;
    };
    if host == protocol::CALLBACK_HOST {
        return match url.fragment() {
            Some(frag) if !frag.is_empty() && frag.len() <= MAX_CALLBACK_FRAGMENT_BYTES => {
                Nav::Callback(frag.to_owned())
            }
            _ => Nav::Deny,
        };
    }
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
        return Nav::Deny;
    }
    if protocol::LOGIN_HOSTS.contains(&host) {
        Nav::Allow
    } else {
        Nav::Deny
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn decode_callback(fragment: &str) -> Result<Value, String> {
    const ERR: &str = "Invalid web login data";
    if fragment.is_empty() || fragment.len() > MAX_CALLBACK_FRAGMENT_BYTES {
        return Err(ERR.into());
    }
    let bytes = fragment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(ERR.into());
            }
            let hi = hex_nibble(bytes[i + 1]).ok_or_else(|| ERR.to_string())?;
            let lo = hex_nibble(bytes[i + 2]).ok_or_else(|| ERR.to_string())?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(out).map_err(|_| ERR.to_string())?;
    serde_json::from_str(&text).map_err(|_| ERR.to_string())
}

pub(crate) async fn settle<F, Fut>(
    pending: &mut Option<Pending>,
    now: u64,
    finish: F,
) -> Result<bool, String>
where
    F: FnOnce(LoginPayload) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    match pending.take() {
        None => Err("Start web login first".into()),
        Some(p) => match p.state {
            WebLoginState::Waiting if p.expires <= now => Err("Web login expired".into()),
            WebLoginState::Waiting => {
                *pending = Some(p);
                Ok(false)
            }
            WebLoginState::Cancelled => Err("Web login was cancelled".into()),
            WebLoginState::Received(payload) => {
                finish(payload).await?;
                Ok(true)
            }
        },
    }
}

async fn finish_login<R: Runtime>(
    cloud: &Cloud<R>,
    payload: LoginPayload,
) -> Result<(), String> {
    let expected_account = payload.account.clone();
    let mut cred = WebCredential {
        access_token: payload.access_token,
        refresh_token: payload.refresh_token,
        expires_at: 0,
        account: payload.account,
        drive_id: payload.drive_id,
        device_id: payload.device_id,
        signing_key: Some(api::new_signing_key()),
        cookies: payload.cookies,
        sync_folder_id: None,
    };

    api::create_session(cloud, &cred).await?;

    let refreshed = api::refresh(cloud, cred.clone()).await.map_err(|e| match e {
        RefreshError::Revoked => SESSION_EXPIRED.to_string(),
        RefreshError::Transient(m) => m,
    })?;
    cred.access_token = refreshed.access_token;
    cred.refresh_token = refreshed.refresh_token;
    cred.expires_at = crate::now().saturating_add(refreshed.expires_in);

    let (verified_account, verified_drive) = api::user_info(cloud, &cred).await?;
    if verified_account != expected_account {
        return Err("Cloud account changed. Reconnect to continue".into());
    }
    cred.drive_id = verified_drive;

    let _guard = cloud.web_session.lock().await;
    cloud.save_web_credential(Some(&cred))
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(crate) fn close<R: Runtime>(app: &AppHandle<R>) {
    if let Some(win) = app.get_webview_window(LOGIN_WINDOW_LABEL) {
        let _ = win.close();
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
async fn handle_desktop_callback<R: Runtime>(
    app: &AppHandle<R>,
    session_id: uuid::Uuid,
    fragment: &str,
) {
    let Ok(decoded) = decode_callback(fragment) else {
        return;
    };
    let Some(token) = decoded.get("token") else {
        return;
    };
    let Some(win) = app.get_webview_window(LOGIN_WINDOW_LABEL) else {
        return;
    };
    let Ok(main_url) = reqwest::Url::parse(protocol::MAIN_SITE_ORIGIN) else {
        return;
    };
    let cookies_json: Vec<Value> = win
        .cookies_for_url(main_url)
        .unwrap_or_default()
        .into_iter()
        .filter(|c| protocol::COOKIE_NAMES.contains(&c.name()) && !c.value().is_empty())
        .map(|c| {
            let domain = c.domain().unwrap_or("www.alipan.com");
            json!({
                "name": c.name(),
                "value": c.value(),
                "domain": domain,
            })
        })
        .collect();
    let assembled = json!({
        "token": token,
        "cookies": cookies_json,
    });
    let Ok(payload) = parse_payload(&assembled) else {
        return;
    };
    let cloud = app.state::<Cloud<R>>();
    let mut guard = cloud.web_login.lock().await;
    if let Some(pending) = guard.as_mut() {
        if pending.id == session_id && matches!(pending.state, WebLoginState::Waiting) {
            pending.state = WebLoginState::Received(payload);
        }
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn open_desktop_window<R: Runtime>(
    app: &AppHandle<R>,
    session_id: uuid::Uuid,
) -> Result<(), String> {
    let login_url = reqwest::Url::parse(protocol::LOGIN_URL)
        .map_err(|_| "Invalid cloud URL".to_string())?;
    let nav_app = app.clone();
    let mut builder = tauri::WebviewWindowBuilder::new(
        app,
        LOGIN_WINDOW_LABEL,
        tauri::WebviewUrl::External(login_url),
    )
    .title("Alipan")
    .incognito(true)
    .initialization_script(INIT_SCRIPT)
    .on_navigation(move |url| match classify(url) {
        Nav::Allow => true,
        Nav::Deny => false,
        Nav::Callback(frag) => {
            let app_handle = nav_app.clone();
            tauri::async_runtime::spawn(async move {
                handle_desktop_callback(&app_handle, session_id, &frag).await;
            });
            false
        }
    });

    if let Ok(cache_dir) = app.path().app_cache_dir() {
        builder = builder.data_directory(cache_dir.join(LOGIN_WINDOW_LABEL));
    }

    let window = builder
        .build()
        .map_err(|_| "Could not open Alipan web login".to_string())?;

    let close_app = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            let app_handle = close_app.clone();
            tauri::async_runtime::spawn(async move {
                let cloud = app_handle.state::<Cloud<R>>();
                let mut guard = cloud.web_login.lock().await;
                if let Some(pending) = guard.as_mut() {
                    if pending.id == session_id && matches!(pending.state, WebLoginState::Waiting) {
                        pending.state = WebLoginState::Cancelled;
                    }
                }
            });
        }
    });

    Ok(())
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(crate) async fn begin<R: Runtime>(
    app: &AppHandle<R>,
    cloud: &Cloud<R>,
) -> Result<Value, String> {
    close(app);
    let session_id = uuid::Uuid::new_v4();
    let expires = crate::now().saturating_add(LOGIN_TIMEOUT_SECS);
    *cloud.web_login.lock().await = Some(Pending {
        id: session_id,
        expires,
        state: WebLoginState::Waiting,
    });

    if let Err(err) = open_desktop_window(app, session_id) {
        let mut guard = cloud.web_login.lock().await;
        if guard.as_ref().is_some_and(|p| p.id == session_id) {
            *guard = None;
        }
        return Err(err);
    }

    Ok(json!({"url": protocol::LOGIN_URL, "expiresAt": expires}))
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) fn close<R: Runtime>(cloud: &Cloud<R>) {
    let _ = cloud
        .native
        .run_mobile_plugin::<Value>("closeWebLogin", json!({}));
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) async fn begin<R: Runtime>(cloud: &Cloud<R>) -> Result<Value, String> {
    close(cloud);
    let expires = crate::now().saturating_add(LOGIN_TIMEOUT_SECS);
    *cloud.web_login.lock().await = Some(Pending {
        id: uuid::Uuid::new_v4(),
        expires,
        state: WebLoginState::Waiting,
    });

    let open_result = cloud.native.run_mobile_plugin::<Value>(
        "openWebLogin",
        json!({
            "url": protocol::LOGIN_URL,
            "callbackHost": protocol::CALLBACK_HOST,
            "initScript": INIT_SCRIPT,
            "loginHosts": protocol::LOGIN_HOSTS,
            "cookieNames": protocol::COOKIE_NAMES,
        }),
    );
    if open_result.is_err() {
        *cloud.web_login.lock().await = None;
        return Err("Could not open Alipan web login".into());
    }

    Ok(json!({"url": protocol::LOGIN_URL, "expiresAt": expires}))
}

fn close_for<R: Runtime>(cloud: &Cloud<R>) {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    close(&cloud.app);
    #[cfg(any(target_os = "ios", target_os = "android"))]
    close(cloud);
}

pub(crate) async fn poll<R: Runtime>(cloud: &Cloud<R>) -> Result<bool, String> {
    let now = crate::now();

    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        let should_query_native = {
            let guard = cloud.web_login.lock().await;
            matches!(
                guard.as_ref(),
                Some(p) if matches!(p.state, WebLoginState::Waiting) && p.expires > now
            )
        };
        if should_query_native {
            let resp = match cloud
                .native
                .run_mobile_plugin::<Value>("pollWebLogin", json!({}))
            {
                Ok(resp) => resp,
                Err(_) => {
                    *cloud.web_login.lock().await = None;
                    close(cloud);
                    return Err("Web login failed".into());
                }
            };
            match resp["state"].as_str() {
                Some("unsupported") => {
                    *cloud.web_login.lock().await = None;
                    close(cloud);
                    return Err(
                        "Alipan web login needs a newer Android System WebView".into(),
                    );
                }
                Some("cancelled") => {
                    let mut guard = cloud.web_login.lock().await;
                    if let Some(pending) = guard.as_mut() {
                        if matches!(pending.state, WebLoginState::Waiting) {
                            pending.state = WebLoginState::Cancelled;
                        }
                    }
                }
                Some("done") => match parse_payload(&resp["payload"]) {
                    Ok(payload) => {
                        let mut guard = cloud.web_login.lock().await;
                        if let Some(pending) = guard.as_mut() {
                            if matches!(pending.state, WebLoginState::Waiting) {
                                pending.state = WebLoginState::Received(payload);
                            }
                        }
                    }
                    Err(err) => {
                        *cloud.web_login.lock().await = None;
                        close(cloud);
                        return Err(err);
                    }
                },
                Some("waiting") => {}
                _ => {
                    *cloud.web_login.lock().await = None;
                    close(cloud);
                    return Err("Invalid web login data".into());
                }
            }
        }
    }

    let mut snapshot = {
        let mut guard = cloud.web_login.lock().await;
        match guard.as_ref() {
            Some(p) if matches!(p.state, WebLoginState::Waiting) && p.expires > now => {
                Some(Pending {
                    id: p.id,
                    expires: p.expires,
                    state: WebLoginState::Waiting,
                })
            }
            _ => guard.take(),
        }
    };

    let had_pending = snapshot.is_some();
    let result = settle(&mut snapshot, now, |payload| finish_login(cloud, payload)).await;
    if had_pending && !matches!(result, Ok(false)) {
        close_for(cloud);
    }
    result
}

pub(crate) async fn disconnect<R: Runtime>(cloud: &Cloud<R>) -> Result<(), String> {
    close_for(cloud);
    *cloud.web_login.lock().await = None;
    let _guard = cloud.web_session.lock().await;
    if let Ok(Some(cred)) = cloud.load_web_credential() {
        if let Ok(cache) = cloud.sync_cache("alipan_web", &cred.account) {
            cache.clear();
        }
    }
    cloud.save_web_credential(None)?;
    cloud.clear_vault_key_for_provider("alipan_web")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alipan_web::StoredCookie;
    use std::cell::Cell;

    fn valid_payload_json() -> Value {
        json!({
            "token": {
                "access_token": "jwt-access-token-sample",
                "refresh_token": "refresh-token-sample-32chars",
                "user_id": "user-id-sample-32chars",
                "default_drive_id": "1234567",
                "device_id": "device-id-sample-32chars",
                "expire_time": "2026-12-15T10:00:00Z"
            },
            "cookies": [
                {
                    "name": "cna",
                    "value": "cna-cookie-24chars",
                    "domain": ".alipan.com"
                },
                {
                    "name": "ctoken",
                    "value": "ctoken-sample",
                    "domain": "www.alipan.com"
                },
                {
                    "name": "SESSIONID",
                    "value": "session-id-sample",
                    "domain": ".aliyundrive.com"
                }
            ]
        })
    }

    #[test]
    fn navigation_allows_only_login_hosts() {
        for ok in protocol::LOGIN_HOSTS {
            assert_eq!(
                classify(&format!("https://{ok}/p").parse().unwrap()),
                Nav::Allow,
                "{ok}"
            );
        }
        for bad in [
            "http://www.alipan.com/",
            "https://www.alipan.com:444/",
            "https://evil.test/",
            "https://10.0.0.1/",
            "https://[::1]/",
            "alipan://x",
            "https://u@www.alipan.com/",
            "https://u:p@www.alipan.com/",
        ] {
            assert_eq!(classify(&bad.parse().unwrap()), Nav::Deny, "{bad}");
        }
    }

    #[test]
    fn callback_is_intercepted_and_size_limited() {
        assert_eq!(
            classify(&"https://alipan-web-callback.invalid/#abc".parse().unwrap()),
            Nav::Callback("abc".into())
        );
        let at_limit = format!(
            "https://alipan-web-callback.invalid/#{}",
            "a".repeat(MAX_CALLBACK_FRAGMENT_BYTES)
        );
        assert!(matches!(
            classify(&at_limit.parse().unwrap()),
            Nav::Callback(f) if f.len() == MAX_CALLBACK_FRAGMENT_BYTES
        ));
        let big = format!(
            "https://alipan-web-callback.invalid/#{}",
            "a".repeat(MAX_CALLBACK_FRAGMENT_BYTES + 1)
        );
        assert_eq!(classify(&big.parse().unwrap()), Nav::Deny);
        assert_eq!(
            classify(&"https://alipan-web-callback.invalid/".parse().unwrap()),
            Nav::Deny
        );
        assert_eq!(
            classify(&"https://alipan-web-callback.invalid/#".parse().unwrap()),
            Nav::Deny
        );
        assert_eq!(
            classify(&"http://alipan-web-callback.invalid/#abc".parse().unwrap()),
            Nav::Deny
        );
    }

    #[test]
    fn payload_rejects_tampering() {
        let assert_invalid = |v: Value, label: &str| {
            let err = parse_payload(&v)
                .err()
                .unwrap_or_else(|| panic!("expected error for {label}"));
            assert_eq!(err, "Invalid web login data", "{label}");
        };

        // Missing refresh_token
        let mut missing_refresh = valid_payload_json();
        missing_refresh["token"]
            .as_object_mut()
            .unwrap()
            .remove("refresh_token");
        assert_invalid(missing_refresh, "missing refresh_token");

        // Extra key "evil" in token
        let mut extra_token_key = valid_payload_json();
        extra_token_key["token"]["evil"] = json!("nope");
        assert_invalid(extra_token_key, "extra key in token");

        // Extra key "evil" at root
        let mut extra_root_key = valid_payload_json();
        extra_root_key["evil"] = json!("nope");
        assert_invalid(extra_root_key, "extra key at root");

        // Empty string
        let mut empty_str = valid_payload_json();
        empty_str["token"]["access_token"] = json!("");
        assert_invalid(empty_str, "empty string");

        // Control char "\n"
        let mut control_char = valid_payload_json();
        control_char["token"]["access_token"] = json!("bad\ntoken");
        assert_invalid(control_char, "control char");

        // > 4096 bytes
        let mut too_long = valid_payload_json();
        too_long["token"]["access_token"] = json!("a".repeat(4097));
        assert_invalid(too_long, "value > 4096 bytes");

        // Non-allowlisted cookie name
        let mut bad_cookie_name = valid_payload_json();
        bad_cookie_name["cookies"] = json!([{
            "name": "evil_cookie",
            "value": "v",
            "domain": ".alipan.com"
        }]);
        assert_invalid(bad_cookie_name, "non-allowlisted cookie name");

        // Foreign cookie domain & suffix spoofing
        for bad_domain in ["evil.test", "alipan.com.evil.test", "notalipan.com", "..alipan.com"] {
            let mut foreign_domain = valid_payload_json();
            foreign_domain["cookies"] = json!([{
                "name": "cna",
                "value": "v",
                "domain": bad_domain
            }]);
            assert_invalid(foreign_domain, bad_domain);
        }

        // Non-JSON fragment and malformed percent-encoding
        assert_eq!(
            decode_callback("not-json").unwrap_err(),
            "Invalid web login data"
        );
        assert_eq!(
            decode_callback("%ZZ").unwrap_err(),
            "Invalid web login data"
        );
        assert_eq!(
            decode_callback("%2").unwrap_err(),
            "Invalid web login data"
        );
        assert_eq!(decode_callback("").unwrap_err(), "Invalid web login data");
    }

    #[test]
    fn payload_accepts_reference_shape() {
        let payload = parse_payload(&valid_payload_json()).unwrap();
        assert_eq!(payload.access_token, "jwt-access-token-sample");
        assert_eq!(payload.refresh_token, "refresh-token-sample-32chars");
        assert_eq!(payload.account, "user-id-sample-32chars");
        assert_eq!(payload.drive_id, "1234567");
        assert_eq!(payload.device_id, "device-id-sample-32chars");
        assert!(
            payload.cookies
                == vec![
                    StoredCookie {
                        name: "cna".into(),
                        value: "cna-cookie-24chars".into(),
                        domain: ".alipan.com".into(),
                    },
                    StoredCookie {
                        name: "ctoken".into(),
                        value: "ctoken-sample".into(),
                        domain: "www.alipan.com".into(),
                    },
                    StoredCookie {
                        name: "SESSIONID".into(),
                        value: "session-id-sample".into(),
                        domain: ".aliyundrive.com".into(),
                    },
                ]
        );

        // Fallback to cna cookie when token.device_id is absent
        let mut no_device_id = valid_payload_json();
        no_device_id["token"].as_object_mut().unwrap().remove("device_id");
        let payload_cna = parse_payload(&no_device_id).unwrap();
        assert_eq!(payload_cna.device_id, "cna-cookie-24chars");

        // Fallback to generated UUID when both token.device_id and cna cookie are absent
        no_device_id["cookies"] = json!([]);
        let payload_uuid = parse_payload(&no_device_id).unwrap();
        assert!(uuid::Uuid::parse_str(&payload_uuid.device_id).is_ok());

        // Percent-encoded callback roundtrip
        let frag = "%7B%22token%22%3A%7B%22access_token%22%3A%22a1%22%7D%7D";
        let decoded = decode_callback(frag).unwrap();
        assert_eq!(decoded["token"]["access_token"], "a1");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn cancelled_login_keeps_existing_credential() {
        let save_count = Cell::new(0usize);
        let mut pending = Some(Pending {
            id: uuid::Uuid::new_v4(),
            expires: 2_000,
            state: WebLoginState::Cancelled,
        });

        let err = settle(&mut pending, 1_000, |_| {
            let save_count = &save_count;
            async move {
                save_count.set(save_count.get() + 1);
                Ok(())
            }
        })
        .await
        .unwrap_err();

        assert_eq!(err, "Web login was cancelled");
        assert_eq!(save_count.get(), 0);
        assert!(pending.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn expired_login_reports_expired() {
        let mut pending = Some(Pending {
            id: uuid::Uuid::new_v4(),
            expires: 1_000,
            state: WebLoginState::Waiting,
        });

        assert_eq!(
            settle(&mut pending, 999, |_| async { panic!("unexpected finish") })
                .await
                .unwrap(),
            false
        );
        assert!(pending.is_some());

        let err = settle(&mut pending, 1_000, |_| async {
            panic!("unexpected finish")
        })
        .await
        .unwrap_err();
        assert_eq!(err, "Web login expired");
        assert!(pending.is_none());

        let err_none = settle(&mut pending, 1_000, |_| async {
            panic!("unexpected finish")
        })
        .await
        .unwrap_err();
        assert_eq!(err_none, "Start web login first");
    }

    #[test]
    fn login_window_has_no_capability() {
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../capabilities"))
            .unwrap()
        {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            assert!(!text.contains("alipan-web-login") && !text.contains("\"*\""));
        }
    }

    #[test]
    fn init_script_only_reads_allowlisted_fields() {
        assert!(INIT_SCRIPT.contains("alipan-web-callback.invalid"));
        assert!(!INIT_SCRIPT.contains("document.cookie"));
        for f in protocol::TOKEN_FIELDS {
            assert!(INIT_SCRIPT.contains(f), "missing {f} in INIT_SCRIPT");
        }
    }
}
