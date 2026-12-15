//! Non-secret API configuration persisted in SQLite settings. The key itself lives in a [`SecretStore`].

use serde::{Deserialize, Serialize};

use super::secret::{SecretError, SecretStore};
use super::{ApiError, ApiKey};
use crate::db::{Db, DbError};

pub const SETTING_API_CONFIG: &str = "design_api.config";
pub const SETTING_CACHE_MAX_BYTES: &str = "design_cache.max_bytes";
pub const DEFAULT_CACHE_MAX_BYTES: u64 = 256 * 1024 * 1024;
const SECRET_NAME: &str = "design-api-key";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ApiConfig {
    pub base_url: String,
    /// Human label for the key (e.g. `cabina-lobby`); not secret.
    pub key_label: String,
}

/// What the UI sees: the config plus whether a key is stored. Never the key.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiConfigView {
    pub base_url: String,
    pub key_label: String,
    pub has_key: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("invalid base URL: it must start with http:// or https://")]
    BadUrl,
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Secret(#[from] SecretError),
}

/// Trims and strips trailing slashes; only http(s) URLs are accepted.
pub fn normalize_base_url(raw: &str) -> Result<String, ConfigError> {
    let t = raw.trim().trim_end_matches('/');
    if (t.starts_with("http://") || t.starts_with("https://")) && t.len() > 8 && !t.contains(char::is_whitespace) {
        Ok(t.to_string())
    } else {
        Err(ConfigError::BadUrl)
    }
}

pub struct ConfigStore<'a> {
    pub db: &'a Db,
    pub secrets: &'a dyn SecretStore,
}

impl ConfigStore<'_> {
    /// Saves URL + label; replaces the key only when `api_key` is `Some` and non-empty.
    pub fn save(&self, base_url: &str, key_label: &str, api_key: Option<&str>) -> Result<ApiConfigView, ConfigError> {
        let cfg = ApiConfig { base_url: normalize_base_url(base_url)?, key_label: key_label.trim().to_string() };
        if let Some(k) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            self.secrets.set(SECRET_NAME, k)?;
        }
        self.db.set_setting(SETTING_API_CONFIG, &cfg)?;
        self.view()
    }

    pub fn view(&self) -> Result<ApiConfigView, ConfigError> {
        let cfg = self.db.get_setting::<ApiConfig>(SETTING_API_CONFIG)?.unwrap_or_default();
        let has_key = self.secrets.get(SECRET_NAME)?.is_some_and(|k| !k.trim().is_empty());
        Ok(ApiConfigView { base_url: cfg.base_url, key_label: cfg.key_label, has_key })
    }

    /// Config + key, or `NotConfigured`.
    pub fn load(&self) -> Result<(String, ApiKey), ApiError> {
        let cfg = self.db.get_setting::<ApiConfig>(SETTING_API_CONFIG).ok().flatten().unwrap_or_default();
        let key = self.secrets.get(SECRET_NAME).ok().flatten().filter(|k| !k.trim().is_empty());
        match (cfg.base_url.is_empty(), key) {
            (false, Some(k)) => Ok((cfg.base_url, ApiKey::new(k))),
            _ => Err(ApiError::NotConfigured),
        }
    }

    pub fn clear_key(&self) -> Result<(), ConfigError> {
        Ok(self.secrets.delete(SECRET_NAME)?)
    }
}

pub fn cache_max_bytes(db: &Db) -> u64 {
    db.get_setting::<u64>(SETTING_CACHE_MAX_BYTES).ok().flatten().filter(|n| *n > 0).unwrap_or(DEFAULT_CACHE_MAX_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design_api::secret::MemorySecretStore;

    fn setup() -> (Db, MemorySecretStore) {
        (Db::open_in_memory().unwrap(), MemorySecretStore::new())
    }

    #[test]
    fn normalizes_url_and_rejects_garbage() {
        assert_eq!(normalize_base_url(" https://x.app/ ").unwrap(), "https://x.app");
        assert!(normalize_base_url("ftp://x").is_err());
        assert!(normalize_base_url("https://").is_err());
        assert!(normalize_base_url("not a url").is_err());
    }

    #[test]
    fn key_goes_to_secret_store_never_to_sqlite() {
        let (db, secrets) = setup();
        let cs = ConfigStore { db: &db, secrets: &secrets };
        let view = cs.save("https://x.app/", "lobby", Some("super-secret-key")).unwrap();
        assert!(view.has_key);
        assert_eq!((view.base_url.as_str(), view.key_label.as_str()), ("https://x.app", "lobby"));
        let dump: Vec<String> = {
            let conn = db.conn();
            let mut st = conn.prepare("SELECT value FROM settings").unwrap();
            st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
        };
        assert!(dump.iter().all(|v| !v.contains("super-secret-key")));
        let (url, key) = cs.load().unwrap();
        assert_eq!(url, "https://x.app");
        assert_eq!(key.expose(), "super-secret-key");
    }

    #[test]
    fn empty_key_on_resave_keeps_existing() {
        let (db, secrets) = setup();
        let cs = ConfigStore { db: &db, secrets: &secrets };
        cs.save("https://x.app", "a", Some("k1")).unwrap();
        cs.save("https://y.app", "b", None).unwrap();
        cs.save("https://y.app", "b", Some("  ")).unwrap();
        assert_eq!(cs.load().unwrap().1.expose(), "k1");
        assert_eq!(cs.load().unwrap().0, "https://y.app");
    }

    #[test]
    fn load_without_key_or_url_is_not_configured() {
        let (db, secrets) = setup();
        let cs = ConfigStore { db: &db, secrets: &secrets };
        assert_eq!(cs.load().unwrap_err(), ApiError::NotConfigured);
        cs.save("https://x.app", "a", None).unwrap();
        assert_eq!(cs.load().unwrap_err(), ApiError::NotConfigured);
        assert!(!cs.view().unwrap().has_key);
    }

    #[test]
    fn cache_cap_defaults_and_overrides() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(cache_max_bytes(&db), DEFAULT_CACHE_MAX_BYTES);
        db.set_setting(SETTING_CACHE_MAX_BYTES, &1000_u64).unwrap();
        assert_eq!(cache_max_bytes(&db), 1000);
    }
}
