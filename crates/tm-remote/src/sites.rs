//! Saved sites in `<user_data>/User/remote-sites.json`. Only connection coordinates are kept; whatever else the UI
//! sends (a password typed in the same dialog, say) is dropped by the whitelist in [`Site`], so a secret can never land
//! in the file.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub kind: String,
    pub host: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub user: String,
    /// "password" or "key"
    #[serde(default)]
    pub auth: Option<String>,
    /// Local path of the private key file (a path, not the key).
    #[serde(default)]
    pub key_path: Option<String>,
    /// Folder to show first after connecting.
    #[serde(default)]
    pub path: Option<String>,
}

pub fn file(user_data: &Path) -> PathBuf {
    user_data.join("User").join("remote-sites.json")
}

pub fn load(user_data: &Path) -> Vec<Site> {
    std::fs::read_to_string(file(user_data)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn store(user_data: &Path, sites: &[Site]) -> Result<(), String> {
    let f = file(user_data);
    let dir = f.parent().ok_or("Bad settings folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot save sites: {e}"))?;
    let tmp = dir.join(".remote-sites.json.tmp");
    let text = serde_json::to_string_pretty(sites).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &f)).map_err(|e| format!("Cannot save sites: {e}"))
}

pub fn validate(s: &Site) -> Result<(), String> {
    if !["ftp", "ftps", "sftp"].contains(&s.kind.as_str()) {
        return Err(format!("Unknown connection type: {}", s.kind));
    }
    if s.host.trim().is_empty() || s.host.chars().any(|c| c.is_control() || c.is_whitespace() || c == '/') {
        return Err("Enter a valid host name".into());
    }
    if s.user.chars().any(char::is_control) {
        return Err("User name contains control characters".into());
    }
    if let Some(a) = &s.auth {
        if a != "password" && a != "key" {
            return Err(format!("Unknown sign-in method: {a}"));
        }
    }
    Ok(())
}

/// Add or replace (by id) a site; a new site gets an id. Returns the stored site.
pub fn save(user_data: &Path, mut site: Site) -> Result<Site, String> {
    validate(&site)?;
    let mut all = load(user_data);
    if site.name.trim().is_empty() {
        site.name = format!("{}@{}", site.user, site.host);
    }
    match all.iter_mut().find(|s| !site.id.is_empty() && s.id == site.id) {
        Some(s) => *s = site.clone(),
        None => {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            site.id = format!("s{stamp:x}");
            all.push(site.clone());
        }
    }
    store(user_data, &all)?;
    Ok(site)
}

pub fn delete(user_data: &Path, id: &str) -> Result<Option<Site>, String> {
    let mut all = load(user_data);
    let Some(i) = all.iter().position(|s| s.id == id) else { return Ok(None) };
    let gone = all.remove(i);
    store(user_data, &all)?;
    Ok(Some(gone))
}

pub fn default_port(kind: &str) -> u16 {
    if kind == "sftp" { 22 } else { 21 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tm_core::testing::temp_dir;

    #[test]
    fn save_load_replace_delete_and_no_secret_fields() {
        let d = temp_dir("sites");
        assert!(load(&d).is_empty());
        let s: Site = serde_json::from_value(json!({"kind": "sftp", "host": "h", "user": "me", "password": "hunter2", "passphrase": "x", "keyPath": "/k"})).unwrap();
        let saved = save(&d, s).unwrap();
        assert!(!saved.id.is_empty());
        assert_eq!(saved.name, "me@h");
        let text = std::fs::read_to_string(file(&d)).unwrap();
        assert!(!text.contains("hunter2") && !text.contains("passphrase") && text.contains("keyPath"));
        let mut again = saved.clone();
        again.name = "Box".into();
        save(&d, again).unwrap();
        let all = load(&d);
        assert_eq!((all.len(), all[0].name.as_str()), (1, "Box"));
        assert_eq!(delete(&d, &saved.id).unwrap().unwrap().host, "h");
        assert_eq!(delete(&d, &saved.id).unwrap(), None);
        assert!(load(&d).is_empty());
    }

    #[test]
    fn validation_and_ports() {
        let mk = |kind: &str, host: &str, user: &str, auth: Option<&str>| Site { id: String::new(), name: String::new(), kind: kind.into(), host: host.into(), port: None, user: user.into(), auth: auth.map(Into::into), key_path: None, path: None };
        assert!(validate(&mk("ftp", "h", "u", None)).is_ok());
        assert!(validate(&mk("http", "h", "u", None)).unwrap_err().contains("Unknown connection type"));
        assert!(validate(&mk("ftp", " ", "u", None)).is_err());
        assert!(validate(&mk("ftp", "a b", "u", None)).is_err());
        assert!(validate(&mk("ftp", "h", "u\n", None)).is_err());
        assert!(validate(&mk("sftp", "h", "u", Some("agent"))).is_err());
        assert!(validate(&mk("sftp", "h", "u", Some("key"))).is_ok());
        assert_eq!((default_port("sftp"), default_port("ftps"), default_port("ftp")), (22, 21, 21));
        let d = temp_dir("sites-bad");
        std::fs::create_dir_all(d.join("User")).unwrap();
        std::fs::write(file(&d), "{not json").unwrap();
        assert!(load(&d).is_empty());
    }
}
