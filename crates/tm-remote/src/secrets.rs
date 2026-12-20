//! Passwords and key passphrases. They never touch a file: either the OS credential store (only when the user ticked
//! "remember") or this process's memory for the session. Tests use [`MemoryStore`] in place of the OS store.
use std::collections::HashMap;
use std::sync::Mutex;

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, key: &str);
}

/// Windows Credential Manager, macOS Keychain or the Secret Service, under the service name "TextMason".
pub struct KeyringStore;

const SERVICE: &str = "TextMason";

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Option<String> {
        keyring::Entry::new(SERVICE, key).ok()?.get_password().ok()
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), String> {
        keyring::Entry::new(SERVICE, key)
            .and_then(|e| e.set_password(secret))
            .map_err(|e| format!("Cannot save the password in the system credential store: {e}"))
    }
    fn delete(&self, key: &str) {
        if let Ok(e) = keyring::Entry::new(SERVICE, key) {
            let _ = e.delete_credential();
        }
    }
}

#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Option<String> {
        lock(&self.0).get(key).cloned()
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), String> {
        lock(&self.0).insert(key.to_string(), secret.to_string());
        Ok(())
    }
    fn delete(&self, key: &str) {
        lock(&self.0).remove(key);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Which secret of which site: `password` or `passphrase` of kind://user@host:port.
pub fn key(kind: &str, user: &str, host: &str, port: u16, what: &str) -> String {
    format!("remote:{kind}://{user}@{host}:{port}#{what}")
}

/// The session cache (always) in front of the persistent store (only for remembered secrets).
pub struct Secrets<'a> {
    pub session: &'a MemoryStore,
    pub persistent: &'a dyn SecretStore,
}

impl Secrets<'_> {
    pub fn get(&self, key: &str) -> Option<String> {
        self.session.get(key).or_else(|| self.persistent.get(key))
    }
    /// After a successful login: keep for the session; persist only when asked, and drop a remembered copy when the
    /// user explicitly unticked "remember".
    pub fn keep(&self, key: &str, secret: &str, remember: Option<bool>) -> Result<(), String> {
        let _ = self.session.set(key, secret);
        match remember {
            Some(true) => self.persistent.set(key, secret),
            Some(false) => {
                self.persistent.delete(key);
                Ok(())
            }
            None => Ok(()),
        }
    }
    /// After a rejected login, so the next attempt asks the user again instead of reusing a wrong password.
    pub fn forget(&self, key: &str) {
        self.session.delete(key);
        self.persistent.delete(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_cache_fronts_the_persistent_store() {
        let (session, disk) = (MemoryStore::default(), MemoryStore::default());
        let s = Secrets { session: &session, persistent: &disk };
        let k = key("sftp", "me", "h", 22, "password");
        assert_eq!(k, "remote:sftp://me@h:22#password");
        assert_eq!(s.get(&k), None);
        s.keep(&k, "pw", None).unwrap();
        assert_eq!((session.get(&k).as_deref(), disk.get(&k)), (Some("pw"), None));
        s.keep(&k, "pw2", Some(true)).unwrap();
        assert_eq!(disk.get(&k).as_deref(), Some("pw2"));
        session.delete(&k);
        assert_eq!(s.get(&k).as_deref(), Some("pw2"));
        s.keep(&k, "pw3", Some(false)).unwrap();
        assert_eq!((s.get(&k).as_deref(), disk.get(&k)), (Some("pw3"), None));
        s.forget(&k);
        assert_eq!(s.get(&k), None);
    }
}
