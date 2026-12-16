//! Provisional Alipan web-session protocol constants and API URL allowlist.
//!
//! All hostnames, endpoints, storage keys, cookie names, app identifiers, and
//! error codes in this module are provisional defaults pending confirmation
//! against Task 0 live browser capture (`docs/alipan-web-protocol.md`).

pub(crate) const WEB_OSS_SUFFIXES: &[&str] = &[
    ".aliyuncs.com",
    ".aliyundrive.net",
    ".alicloudccp.com",
    ".alipan.com",
    ".aliyundrive.com",
];

pub(crate) const API_HOSTS: &[&str] = &[
    "api.alipan.com",
    "api.aliyundrive.com",
    "auth.alipan.com",
    "auth.aliyundrive.com",
];

pub(crate) const LOGIN_HOSTS: &[&str] = &[
    "www.alipan.com",
    "alipan.com",
    "auth.alipan.com",
    "passport.alipan.com",
    "passport.aliyundrive.com",
    "www.aliyundrive.com",
];

pub(crate) const LOGIN_URL: &str = "https://www.alipan.com/sign/in";

#[cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]
pub(crate) const MAIN_SITE_ORIGIN: &str = "https://www.alipan.com";

#[allow(dead_code)]
pub(crate) const MAIN_SITE_HOSTS: &[&str] = &[
    "www.alipan.com",
    "alipan.com",
    "www.aliyundrive.com",
];

pub(crate) const CALLBACK_HOST: &str = "alipan-web-callback.invalid";

pub(crate) const OSS_REFERER: &str = "https://www.alipan.com/";

pub(crate) const OSS_LEGACY_REFERER: &str = "https://www.aliyundrive.com/";

pub(crate) const OSS_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[allow(dead_code)]
pub(crate) const TOKEN_STORAGE_KEY: &str = "token";

pub(crate) const TOKEN_FIELDS: &[&str] = &[
    "access_token",
    "refresh_token",
    "user_id",
    "default_drive_id",
    "device_id",
    "expire_time",
];

pub(crate) const REQUIRED_TOKEN_FIELDS: &[&str] = &[
    "access_token",
    "refresh_token",
    "user_id",
    "default_drive_id",
];

#[allow(dead_code)]
pub(crate) const DEVICE_ID_SOURCE: &str = "token.device_id";

pub(crate) const COOKIE_NAMES: &[&str] = &["cna", "ctoken", "SESSIONID"];

pub(crate) const SIGN_APP_ID: &str = "5dde4e1bdf9e4966b387ba58f4b3fdc3";

pub(crate) const REFRESH_URL: &str = "https://auth.alipan.com/v2/account/token";

pub(crate) const USER_URL: &str = "https://api.alipan.com/adrive/v2/user/get";

pub(crate) const CREATE_SESSION_URL: &str =
    "https://api.alipan.com/users/v1/users/device/create_session";

pub(crate) const LIST_URL: &str = "https://api.alipan.com/adrive/v3/file/list";

pub(crate) const CREATE_URL: &str = "https://api.alipan.com/adrive/v2/file/createWithFolders";

pub(crate) const COMPLETE_URL: &str = "https://api.alipan.com/v2/file/complete";

pub(crate) const DOWNLOAD_URL: &str = "https://api.alipan.com/v2/file/get_download_url";

pub(crate) const REFRESH_REVOKED_CODES: &[&str] = &[
    "InvalidParameter.RefreshToken",
    "RefreshTokenExpired",
    "UserNotExists",
    "InvalidToken",
    "AccessTokenInvalid",
];

pub(crate) const PRE_HASH_MATCHED_CODE: &str = "PreHashMatched";

#[allow(dead_code)]
pub(crate) const PROOF_VERSION: &str = "v1";

pub(crate) fn api_url(value: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(value).map_err(|_| "Invalid cloud URL")?;
    let host = url.host_str().ok_or("Invalid cloud URL")?;
    let is_ip_literal = host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[');
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || is_ip_literal
        || !API_HOSTS.iter().any(|allowed| *allowed == host)
    {
        return Err("Unexpected cloud API URL".into());
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_suffixes_accept_web_object_hosts() {
        assert!(crate::alipan::signed_url(
            "https://cn-beijing-data.aliyundrive.net/x?sig=1",
            WEB_OSS_SUFFIXES
        )
        .is_ok());
        assert!(crate::alipan::signed_url(
            "https://aliyundrive.net.evil.test/x",
            WEB_OSS_SUFFIXES
        )
        .is_err());
    }

    #[test]
    fn api_url_requires_exact_allowlisted_host() {
        for endpoint in [
            REFRESH_URL,
            USER_URL,
            CREATE_SESSION_URL,
            LIST_URL,
            CREATE_URL,
            COMPLETE_URL,
            DOWNLOAD_URL,
        ] {
            assert!(api_url(endpoint).is_ok(), "{endpoint}");
        }
        for bad in [
            "http://api.alipan.com/x",
            "https://api.alipan.com:8443/x",
            "https://evil.api.alipan.com/x",
            "https://api.alipan.com.evil.test/x",
            "https://u@api.alipan.com/x",
            "https://u:p@api.alipan.com/x",
            "https://127.0.0.1/x",
            "https://[::1]/x",
        ] {
            assert!(api_url(bad).is_err(), "{bad}");
        }
    }
}
