//! Secret storage for the API key. The key never goes into SQLite; on Windows it lives in
//! Credential Manager (generic credential), elsewhere in memory only.

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("secret store error: {0}")]
pub struct SecretError(pub String);

pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>, SecretError>;
    fn set(&self, name: &str, value: &str) -> Result<(), SecretError>;
    fn delete(&self, name: &str) -> Result<(), SecretError>;
}

/// In-memory store: tests and non-Windows builds.
#[derive(Default)]
pub struct MemorySecretStore {
    map: Mutex<HashMap<String, String>>,
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, name: &str) -> Result<Option<String>, SecretError> {
        Ok(self.map.lock().unwrap_or_else(|p| p.into_inner()).get(name).cloned())
    }
    fn set(&self, name: &str, value: &str) -> Result<(), SecretError> {
        self.map.lock().unwrap_or_else(|p| p.into_inner()).insert(name.into(), value.into());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), SecretError> {
        self.map.lock().unwrap_or_else(|p| p.into_inner()).remove(name);
        Ok(())
    }
}

#[cfg(windows)]
pub use wincred::WindowsCredentialStore;

#[cfg(windows)]
mod wincred {
    use super::{SecretError, SecretStore};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };

    /// Windows Credential Manager, scoped under a target prefix (e.g. `cabina-propia/`).
    pub struct WindowsCredentialStore {
        prefix: String,
    }

    impl WindowsCredentialStore {
        pub fn new(prefix: &str) -> Self {
            Self { prefix: prefix.to_string() }
        }

        fn target(&self, name: &str) -> Vec<u16> {
            format!("{}{}", self.prefix, name).encode_utf16().chain(std::iter::once(0)).collect()
        }
    }

    impl SecretStore for WindowsCredentialStore {
        fn get(&self, name: &str) -> Result<Option<String>, SecretError> {
            let target = self.target(name);
            let mut out: *mut CREDENTIALW = std::ptr::null_mut();
            // SAFETY: `target` is NUL-terminated and outlives the call; `out` is freed with CredFree below.
            unsafe {
                if CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut out).is_err() {
                    return if GetLastError() == ERROR_NOT_FOUND { Ok(None) } else { Err(SecretError("CredReadW failed".into())) };
                }
                let cred = &*out;
                let bytes = std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize);
                let value = String::from_utf8(bytes.to_vec()).map_err(|_| SecretError("stored secret is not UTF-8".into()));
                CredFree(out as *const _);
                value.map(Some)
            }
        }

        fn set(&self, name: &str, value: &str) -> Result<(), SecretError> {
            let mut target = self.target(name);
            let mut blob = value.as_bytes().to_vec();
            let cred = CREDENTIALW {
                Flags: CRED_FLAGS(0),
                Type: CRED_TYPE_GENERIC,
                TargetName: windows::core::PWSTR(target.as_mut_ptr()),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            // SAFETY: the pointers inside `cred` reference `target`/`blob`, alive for the whole call.
            unsafe { CredWriteW(&cred, 0) }.map_err(|_| SecretError("CredWriteW failed".into()))
        }

        fn delete(&self, name: &str) -> Result<(), SecretError> {
            let target = self.target(name);
            // SAFETY: NUL-terminated target.
            unsafe {
                match CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) {
                    Ok(()) => Ok(()),
                    Err(_) if GetLastError() == ERROR_NOT_FOUND => Ok(()),
                    Err(_) => Err(SecretError("CredDeleteW failed".into())),
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn roundtrips_through_credential_manager() {
            let store = WindowsCredentialStore::new("cabina-propia-test/");
            let name = format!("roundtrip-{}", std::process::id());
            assert_eq!(store.get(&name).unwrap(), None);
            store.set(&name, "valor-secreto").unwrap();
            assert_eq!(store.get(&name).unwrap().as_deref(), Some("valor-secreto"));
            store.set(&name, "otro").unwrap();
            assert_eq!(store.get(&name).unwrap().as_deref(), Some("otro"));
            store.delete(&name).unwrap();
            assert_eq!(store.get(&name).unwrap(), None);
            store.delete(&name).unwrap();
        }
    }
}

/// Real store for the platform: Credential Manager on Windows, memory elsewhere.
pub fn default_secret_store() -> std::sync::Arc<dyn SecretStore> {
    #[cfg(windows)]
    {
        std::sync::Arc::new(WindowsCredentialStore::new("cabina-propia/"))
    }
    #[cfg(not(windows))]
    {
        std::sync::Arc::new(MemorySecretStore::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_roundtrip() {
        let s = MemorySecretStore::new();
        assert_eq!(s.get("k").unwrap(), None);
        s.set("k", "v").unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some("v"));
        s.delete("k").unwrap();
        assert_eq!(s.get("k").unwrap(), None);
    }
}
