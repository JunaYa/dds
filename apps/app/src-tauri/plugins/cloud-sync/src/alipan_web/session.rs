use std::future::Future;
use tauri::Runtime;
use tokio::sync::Mutex;

use crate::{Cloud, SecretSlot};

use super::{api, WebCredential};

pub(crate) const SESSION_EXPIRED: &str = "Alipan web session expired. Open web login to continue";

#[derive(PartialEq, Eq, Debug)]
pub(crate) enum RefreshError {
    Revoked,
    Transient(String),
}

#[derive(Clone)]
pub(crate) struct Refreshed {
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) expires_in: u64,
}

pub(crate) fn needs_refresh(c: &WebCredential, now: u64) -> bool {
    c.expires_at <= now.saturating_add(300)
}

pub(crate) async fn fresh_credential<L, S, F, Fut>(
    lock: &Mutex<()>,
    load: L,
    save: S,
    refresh: F,
    account: Option<&str>,
    force: Option<&str>,
    now: u64,
) -> Result<WebCredential, String>
where
    L: Fn() -> Result<Option<WebCredential>, String>,
    S: Fn(Option<&WebCredential>) -> Result<(), String>,
    F: Fn(WebCredential) -> Fut,
    Fut: Future<Output = Result<Refreshed, RefreshError>>,
{
    let _guard = lock.lock().await;

    let mut cred = load()?.ok_or_else(|| "Connect Alipan web first".to_string())?;

    if account.is_some_and(|expected| expected != cred.account) {
        return Err("Cloud account changed. Reconnect to continue".into());
    }

    if let Some(stale_token) = force {
        if cred.access_token != stale_token {
            return Ok(cred);
        }
    } else if !needs_refresh(&cred, now) {
        return Ok(cred);
    }

    match refresh(cred.clone()).await {
        Ok(refreshed) => {
            cred.access_token = refreshed.access_token;
            cred.refresh_token = refreshed.refresh_token;
            cred.expires_at = now.saturating_add(refreshed.expires_in);
            save(Some(&cred))?;
            Ok(cred)
        }
        Err(RefreshError::Revoked) => {
            save(None)?;
            Err(SESSION_EXPIRED.into())
        }
        Err(RefreshError::Transient(err)) => Err(err),
    }
}

impl<R: Runtime> Cloud<R> {
    pub(crate) fn load_web_credential(&self) -> Result<Option<WebCredential>, String> {
        self.secret(SecretSlot::AlipanWeb)?
            .map(|raw| serde_json::from_str(&raw).map_err(|_| "Reconnect Alipan web".to_string()))
            .transpose()
    }

    pub(crate) fn save_web_credential(&self, cred: Option<&WebCredential>) -> Result<(), String> {
        let serialized = cred
            .map(|c| {
                serde_json::to_string(c)
                    .map_err(|_| "Could not save secure credentials".to_string())
            })
            .transpose()?;
        self.save_secret(SecretSlot::AlipanWeb, serialized)
    }

    pub(crate) async fn web_credentials(
        &self,
        account: Option<&str>,
        force: Option<&str>,
    ) -> Result<WebCredential, String> {
        fresh_credential(
            &self.web_session,
            || self.load_web_credential(),
            |c| self.save_web_credential(c),
            |c| api::refresh(self, c),
            account,
            force,
            crate::now(),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn cred(expires_at: u64) -> WebCredential {
        WebCredential {
            access_token: "a1".into(),
            refresh_token: "r1".into(),
            expires_at,
            account: "u1".into(),
            drive_id: "d1".into(),
            device_id: "dev1".into(),
            signing_key: Some("k1".into()),
            cookies: vec![],
            sync_folder_id: None,
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn valid_token_is_returned_without_refresh() {
        let now = 1_000;
        let lock = Mutex::new(());
        let initial = cred(now + 3600);
        assert!(!needs_refresh(&initial, now));
        assert!(needs_refresh(&cred(now + 300), now));
        assert!(!needs_refresh(&cred(now + 301), now));
        assert!(needs_refresh(&cred(u64::MAX), u64::MAX));

        let got = fresh_credential(
            &lock,
            || Ok(Some(initial.clone())),
            |_| panic!("save should not be called"),
            |_| async move { panic!("refresh should not be called") },
            Some("u1"),
            None,
            now,
        )
        .await
        .unwrap();

        assert_eq!(got.access_token, "a1");
        assert_eq!(got.refresh_token, "r1");
        assert_eq!(got.expires_at, now + 3600);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn near_expiry_refreshes_and_saves_before_returning() {
        let now = 1_000;
        let lock = Mutex::new(());
        let store = RefCell::new(Some(cred(now + 100)));
        let save_count = Cell::new(0usize);

        let got = fresh_credential(
            &lock,
            || Ok(store.borrow().clone()),
            |next| {
                save_count.set(save_count.get() + 1);
                let saved = next.expect("expected Some credential on save");
                assert_eq!(saved.access_token, "a2");
                assert_eq!(saved.refresh_token, "r2");
                assert_eq!(saved.expires_at, now + 7200);
                *store.borrow_mut() = Some(saved.clone());
                Ok(())
            },
            |_| async move {
                Ok(Refreshed {
                    access_token: "a2".into(),
                    refresh_token: "r2".into(),
                    expires_in: 7200,
                })
            },
            Some("u1"),
            None,
            now,
        )
        .await
        .unwrap();

        assert_eq!(save_count.get(), 1);
        assert_eq!(got.access_token, "a2");
        assert_eq!(got.refresh_token, "r2");
        assert_eq!(got.expires_at, now + 7200);
        let stored = store.borrow().clone().unwrap();
        assert_eq!(stored.access_token, "a2");
        assert_eq!(stored.refresh_token, "r2");
        assert_eq!(stored.expires_at, now + 7200);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn save_failure_is_an_error_and_new_token_is_not_returned() {
        let now = 1_000;
        let lock = Mutex::new(());
        let initial = cred(now + 100);

        let res = fresh_credential(
            &lock,
            || Ok(Some(initial.clone())),
            |_| Err("Could not save secure credentials".into()),
            |_| async move {
                Ok(Refreshed {
                    access_token: "a2".into(),
                    refresh_token: "r2".into(),
                    expires_in: 7200,
                })
            },
            Some("u1"),
            None,
            now,
        )
        .await;

        match res {
            Err(err) => assert_eq!(err, "Could not save secure credentials"),
            Ok(_) => panic!("expected save failure to fail fresh_credential"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn revoked_refresh_clears_slot_and_reports_expired() {
        let now = 1_000;
        let lock = Mutex::new(());
        let store = RefCell::new(Some(cred(now + 100)));
        let cleared = Cell::new(false);

        let res = fresh_credential(
            &lock,
            || Ok(store.borrow().clone()),
            |next| {
                assert!(next.is_none(), "expected save(None) on revocation");
                cleared.set(true);
                *store.borrow_mut() = None;
                Ok(())
            },
            |_| async move { Err(RefreshError::Revoked) },
            Some("u1"),
            None,
            now,
        )
        .await;

        match res {
            Err(err) => assert_eq!(err, SESSION_EXPIRED),
            Ok(_) => panic!("expected SESSION_EXPIRED error"),
        }
        assert!(cleared.get());
        assert!(store.borrow().is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn transient_refresh_failure_keeps_credential() {
        let now = 1_000;
        let lock = Mutex::new(());
        let store = RefCell::new(Some(cred(now + 100)));
        let save_called = Cell::new(false);

        let res = fresh_credential(
            &lock,
            || Ok(store.borrow().clone()),
            |_| {
                save_called.set(true);
                Ok(())
            },
            |_| async move {
                Err(RefreshError::Transient(
                    "Cloud network request failed".into(),
                ))
            },
            Some("u1"),
            None,
            now,
        )
        .await;

        match res {
            Err(err) => assert_eq!(err, "Cloud network request failed"),
            Ok(_) => panic!("expected transient error"),
        }
        assert!(!save_called.get());
        assert_eq!(store.borrow().as_ref().unwrap().access_token, "a1");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn account_mismatch_is_rejected_before_refresh() {
        let now = 1_000;
        let lock = Mutex::new(());
        let initial = cred(now + 100);

        let res = fresh_credential(
            &lock,
            || Ok(Some(initial.clone())),
            |_| panic!("save should not be called"),
            |_| async move { panic!("refresh should not be called") },
            Some("u2"),
            None,
            now,
        )
        .await;

        match res {
            Err(err) => assert_eq!(err, "Cloud account changed. Reconnect to continue"),
            Ok(_) => panic!("expected account mismatch error"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn concurrent_callers_refresh_once() {
        let now = 1_000;
        let lock = Mutex::new(());
        let store = RefCell::new(Some(cred(now + 100)));
        let refresh_count = Cell::new(0usize);

        let load = || Ok(store.borrow().clone());
        let save = |next: Option<&WebCredential>| {
            *store.borrow_mut() = next.cloned();
            Ok(())
        };
        let refresh = |_| {
            let count = &refresh_count;
            async move {
                count.set(count.get() + 1);
                tokio::task::yield_now().await;
                Ok(Refreshed {
                    access_token: "a2".into(),
                    refresh_token: "r2".into(),
                    expires_in: 7200,
                })
            }
        };

        let (r1, r2) = tokio::join!(
            fresh_credential(&lock, load, save, refresh, Some("u1"), None, now),
            fresh_credential(&lock, load, save, refresh, Some("u1"), None, now),
        );

        let c1 = r1.unwrap();
        let c2 = r2.unwrap();
        assert_eq!(refresh_count.get(), 1);
        assert_eq!(c1.access_token, "a2");
        assert_eq!(c2.access_token, "a2");
        assert_eq!(c1.refresh_token, "r2");
        assert_eq!(c2.refresh_token, "r2");
        assert_eq!(c1.expires_at, now + 7200);
        assert_eq!(c2.expires_at, now + 7200);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn forced_refresh_skips_when_another_caller_already_rotated() {
        let now = 1_000;
        let lock = Mutex::new(());
        let mut rotated = cred(now + 7200);
        rotated.access_token = "a2".into();

        let got = fresh_credential(
            &lock,
            || Ok(Some(rotated.clone())),
            |_| panic!("save should not be called"),
            |_| async move { panic!("refresh should not be called") },
            Some("u1"),
            Some("a1"),
            now,
        )
        .await
        .unwrap();

        assert_eq!(got.access_token, "a2");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn missing_credential_reports_connect_first() {
        let now = 1_000;
        let lock = Mutex::new(());

        let res = fresh_credential(
            &lock,
            || Ok(None),
            |_| panic!("save should not be called"),
            |_| async move { panic!("refresh should not be called") },
            Some("u1"),
            None,
            now,
        )
        .await;

        match res {
            Err(err) => assert_eq!(err, "Connect Alipan web first"),
            Ok(_) => panic!("expected missing credential error"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn forced_refresh_rotates_when_token_matches() {
        let now = 1_000;
        let lock = Mutex::new(());
        let store = RefCell::new(Some(cred(now + 3600)));
        let save_count = Cell::new(0usize);

        let got = fresh_credential(
            &lock,
            || Ok(store.borrow().clone()),
            |next| {
                save_count.set(save_count.get() + 1);
                *store.borrow_mut() = next.cloned();
                Ok(())
            },
            |_| async move {
                Ok(Refreshed {
                    access_token: "a2".into(),
                    refresh_token: "r2".into(),
                    expires_in: 7200,
                })
            },
            Some("u1"),
            Some("a1"),
            now,
        )
        .await
        .unwrap();

        assert_eq!(save_count.get(), 1);
        assert_eq!(got.access_token, "a2");
        assert_eq!(got.refresh_token, "r2");
        assert_eq!(got.expires_at, now + 7200);
        assert_eq!(store.borrow().as_ref().unwrap().access_token, "a2");
    }
}
