//! The Claude API key lives only in the OS credential store (and in memory once read); never in a file or a log.
//! Tests use [`MemoryStore`] in place of the OS store.
use std::collections::HashMap;
use std::sync::Mutex;

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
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
            .map_err(|e| format!("Cannot save the API key in the system credential store: {e}"))
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(SERVICE, key).map_err(|e| format!("Cannot open the system credential store: {e}"))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("Cannot remove the API key from the system credential store: {e}")),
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
    fn delete(&self, key: &str) -> Result<(), String> {
        lock(&self.0).remove(key);
        Ok(())
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A pasted key is trimmed; anything that cannot be a key (spaces inside, control characters, absurd length) is refused
/// before it reaches the credential store.
pub fn normalize_key(raw: &str) -> Result<String, String> {
    let k = raw.trim();
    if k.is_empty() {
        return Err("The API key is empty".into());
    }
    if k.len() > 512 {
        return Err("That does not look like an API key (too long)".into());
    }
    if !k.chars().all(|c| c.is_ascii_graphic()) {
        return Err("That does not look like an API key (it contains spaces or unusual characters)".into());
    }
    Ok(k.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trip() {
        let s = MemoryStore::default();
        assert_eq!(s.get("k"), None);
        s.set("k", "v").unwrap();
        assert_eq!(s.get("k").as_deref(), Some("v"));
        s.delete("k").unwrap();
        s.delete("k").unwrap();
        assert_eq!(s.get("k"), None);
    }

    #[test]
    fn keys_are_trimmed_and_checked() {
        assert_eq!(normalize_key("  sk-ant-abc_123\n").unwrap(), "sk-ant-abc_123");
        assert!(normalize_key("   ").unwrap_err().contains("empty"));
        assert!(normalize_key("sk ant").unwrap_err().contains("spaces"));
        assert!(normalize_key("sk\u{7}x").is_err());
        assert!(normalize_key("ключ").is_err());
        assert!(normalize_key(&"a".repeat(513)).unwrap_err().contains("too long"));
        assert!(normalize_key(&"a".repeat(512)).is_ok());
    }

    #[test]
    fn poisoned_lock_still_answers() {
        let s = std::sync::Arc::new(MemoryStore::default());
        let s2 = s.clone();
        let _ = std::thread::spawn(move || {
            let _g = s2.0.lock().unwrap();
            panic!("poison");
        })
        .join();
        s.set("a", "b").unwrap();
        assert_eq!(s.get("a").as_deref(), Some("b"));
    }
}
