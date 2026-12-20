//! SSH host key trust. Keys are looked up in the user's OpenSSH `~/.ssh/known_hosts` (read only, so hosts already
//! trusted from a terminal are not asked about again) and in TextMason's own `<user_data>/User/known_hosts`, the only
//! file written. An unknown host is confirmed by the user with its fingerprint; a changed key is refused.
use russh::keys::{known_hosts, HashAlg, PublicKey};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub enum Status {
    Known,
    Unknown,
    /// A different key of the same type is recorded: possible man-in-the-middle. Carries the file and line.
    Changed(PathBuf, usize),
}

pub fn own_file(user_data: &Path) -> PathBuf {
    user_data.join("User").join("known_hosts")
}

pub fn files(user_data: &Path, home: Option<PathBuf>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = home.map(|h| h.join(".ssh").join("known_hosts")).into_iter().collect();
    v.push(own_file(user_data));
    v
}

pub fn check(host: &str, port: u16, key: &PublicKey, files: &[PathBuf]) -> Status {
    let mut known = false;
    for f in files {
        // A file with a line this library cannot parse (a key type it does not know) gives no answer either way.
        let Ok(entries) = known_hosts::known_host_keys_path(host, port, f) else { continue };
        for (line, recorded) in entries {
            if recorded.algorithm() == key.algorithm() {
                if recorded.key_data() == key.key_data() {
                    known = true;
                } else {
                    return Status::Changed(f.clone(), line);
                }
            }
        }
    }
    if known { Status::Known } else { Status::Unknown }
}

pub fn learn(host: &str, port: u16, key: &PublicKey, user_data: &Path) -> Result<(), String> {
    known_hosts::learn_known_hosts_path(host, port, key, own_file(user_data)).map_err(|e| format!("Cannot record the host key: {e}"))
}

pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

pub fn unknown_prompt(host: &str, port: u16, key: &PublicKey) -> (String, String) {
    let at = if port == 22 { host.to_string() } else { format!("{host}:{port}") };
    (
        format!("Connect to {at}?"),
        format!(
            "TextMason has not connected to {at} before and cannot confirm that it is the computer you expect.\n\n{} key fingerprint:\n{}\n\nCompare it with the fingerprint your server administrator gave you. If it matches, the key is remembered and you will not be asked again.",
            key.algorithm().as_str(),
            fingerprint(key)
        ),
    )
}

pub fn changed_error(host: &str, file: &Path, line: usize, key: &PublicKey) -> String {
    format!(
        "[hostkey-changed] The host key of {host} has changed (now {}). Someone could be intercepting the connection, or the server was reinstalled. If you are sure the change is legitimate, remove line {line} of {} and connect again.",
        fingerprint(key),
        file.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::{Algorithm, PrivateKey};
    use tm_core::testing::temp_dir;

    fn key() -> PublicKey {
        PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap().public_key().clone()
    }

    #[test]
    fn unknown_then_learned_then_changed() {
        let d = temp_dir("hk");
        let home = temp_dir("hk-home");
        let fs = files(&d, Some(home.clone()));
        assert_eq!(fs.len(), 2);
        let (k1, k2) = (key(), key());
        assert_eq!(check("h", 2222, &k1, &fs), Status::Unknown);
        learn("h", 2222, &k1, &d).unwrap();
        assert_eq!(check("h", 2222, &k1, &fs), Status::Known);
        assert_eq!(check("h", 22, &k1, &fs), Status::Unknown, "the port is part of the identity");
        match check("h", 2222, &k2, &fs) {
            Status::Changed(f, line) => {
                assert_eq!(f, own_file(&d));
                let text = std::fs::read_to_string(&f).unwrap();
                assert!(text.lines().nth(line - 1).unwrap().starts_with("[h]:2222 ssh-ed25519"));
                assert!(changed_error("h", &own_file(&d), 1, &k2).starts_with("[hostkey-changed]"));
            }
            s => panic!("{s:?}"),
        }
    }

    #[test]
    fn openssh_file_is_read_and_bad_files_are_ignored() {
        let d = temp_dir("hk2");
        let home = temp_dir("hk2-home");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        let k = key();
        let line = format!("h {}\n", k.to_openssh().unwrap());
        std::fs::write(home.join(".ssh").join("known_hosts"), line).unwrap();
        assert_eq!(check("h", 22, &k, &files(&d, Some(home.clone()))), Status::Known);
        std::fs::write(home.join(".ssh").join("known_hosts"), "h ssh-ed25519 !!notbase64!!\n").unwrap();
        assert_eq!(check("h", 22, &k, &files(&d, Some(home))), Status::Unknown);
        assert_eq!(files(&d, None).len(), 1);
    }

    #[test]
    fn prompt_shows_the_fingerprint() {
        let k = key();
        let (title, detail) = unknown_prompt("h", 2222, &k);
        assert_eq!(title, "Connect to h:2222?");
        assert!(detail.contains("ssh-ed25519") && detail.contains(&fingerprint(&k)) && fingerprint(&k).starts_with("SHA256:"));
        assert_eq!(unknown_prompt("h", 22, &k).0, "Connect to h?");
    }
}
