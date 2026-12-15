use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) mod api;
#[allow(dead_code)]
pub(crate) mod hashing;
pub(crate) mod login;
pub(crate) mod protocol;
pub(crate) mod session;

const MAX_PAYLOAD_FIELD_BYTES: usize = 4096;
const INVALID_PAYLOAD: &str = "Invalid web login data";

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct StoredCookie {
    pub(crate) name: String,
    pub(crate) value: String,
    pub(crate) domain: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct WebCredential {
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) expires_at: u64,
    pub(crate) account: String,
    pub(crate) drive_id: String,
    pub(crate) device_id: String,
    pub(crate) signing_key: Option<String>,
    pub(crate) cookies: Vec<StoredCookie>,
    pub(crate) sync_folder_id: Option<String>,
}

pub(crate) struct LoginPayload {
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) account: String,
    pub(crate) drive_id: String,
    pub(crate) device_id: String,
    pub(crate) cookies: Vec<StoredCookie>,
}

pub(crate) enum WebLoginState {
    Waiting,
    Received(LoginPayload),
    Cancelled,
}

fn valid_payload_str(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= MAX_PAYLOAD_FIELD_BYTES
                && !s.chars().any(char::is_control)
        })
        .ok_or_else(|| INVALID_PAYLOAD.to_string())
}

fn allowed_cookie_domain(domain: &str) -> bool {
    let trimmed = domain.strip_prefix('.').unwrap_or(domain);
    if trimmed.is_empty()
        || trimmed.starts_with('.')
        || trimmed.ends_with('.')
        || trimmed.contains("..")
        || trimmed
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
    {
        return false;
    }
    let host = trimmed.to_ascii_lowercase();
    let matches_or_subdomain = |base: &str| {
        host == base
            || (host.len() > base.len()
                && host.ends_with(base)
                && host.as_bytes()[host.len() - base.len() - 1] == b'.')
    };
    host == "alipan.com"
        || host == "aliyundrive.com"
        || protocol::LOGIN_HOSTS.iter().any(|&h| matches_or_subdomain(h))
        || protocol::API_HOSTS.iter().any(|&h| matches_or_subdomain(h))
}

pub(crate) fn parse_payload(v: &Value) -> Result<LoginPayload, String> {
    let root = v.as_object().ok_or_else(|| INVALID_PAYLOAD.to_string())?;
    if root.len() != 2 || !root.contains_key("token") || !root.contains_key("cookies") {
        return Err(INVALID_PAYLOAD.into());
    }

    let token = root["token"]
        .as_object()
        .ok_or_else(|| INVALID_PAYLOAD.to_string())?;

    for (key, value) in token {
        if !protocol::TOKEN_FIELDS.contains(&key.as_str()) {
            return Err(INVALID_PAYLOAD.into());
        }
        valid_payload_str(value)?;
    }

    for &required in protocol::REQUIRED_TOKEN_FIELDS {
        if !token.contains_key(required) {
            return Err(INVALID_PAYLOAD.into());
        }
    }

    let raw_cookies = root["cookies"]
        .as_array()
        .ok_or_else(|| INVALID_PAYLOAD.to_string())?;
    let mut cookies = Vec::with_capacity(raw_cookies.len());
    for entry in raw_cookies {
        let obj = entry.as_object().ok_or_else(|| INVALID_PAYLOAD.to_string())?;
        if obj.len() != 3
            || !obj.contains_key("name")
            || !obj.contains_key("value")
            || !obj.contains_key("domain")
        {
            return Err(INVALID_PAYLOAD.into());
        }
        let name = valid_payload_str(&obj["name"])?;
        let value = valid_payload_str(&obj["value"])?;
        let domain = valid_payload_str(&obj["domain"])?;
        if !protocol::COOKIE_NAMES.contains(&name) || !allowed_cookie_domain(domain) {
            return Err(INVALID_PAYLOAD.into());
        }
        cookies.push(StoredCookie {
            name: name.to_owned(),
            value: value.to_owned(),
            domain: domain.to_owned(),
        });
    }

    let access_token = valid_payload_str(&token["access_token"])?.to_owned();
    let refresh_token = valid_payload_str(&token["refresh_token"])?.to_owned();
    let account = valid_payload_str(&token["user_id"])?.to_owned();
    let drive_id = valid_payload_str(&token["default_drive_id"])?.to_owned();
    let device_id = token
        .get("device_id")
        .and_then(|v| valid_payload_str(v).ok())
        .map(str::to_owned)
        .or_else(|| {
            cookies
                .iter()
                .find(|c| c.name == "cna")
                .map(|c| c.value.clone())
        })
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    Ok(LoginPayload {
        access_token,
        refresh_token,
        account,
        drive_id,
        device_id,
        cookies,
    })
}
