//! Names of Civitai-compatible hosts and their API keys.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::net::IpAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use lp_core::Secret;
use lp_core::online::BUILT_IN_HOSTS;
use reqwest::Url;

use crate::files;

/// A host together with the key that belongs to it, and to no other host.
#[derive(Debug, Clone)]
pub struct Host {
    pub name: String,
    pub key: Option<Secret>,
}

impl Host {
    pub fn url(&self, path: &str) -> String {
        base_url(&self.name) + path
    }
}

/// Plain HTTP is only used for a server on this computer.
fn base_url(host: &str) -> String {
    let local = Url::parse(&format!("http://{host}")).is_ok_and(|url| is_local(&url));
    format!("{}://{host}", if local { "http" } else { "https" })
}

pub fn is_local(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let address = host.trim_start_matches('[').trim_end_matches(']');
    host == "localhost" || address.parse().is_ok_and(|ip: IpAddr| ip.is_loopback())
}

/// Host name, with the port if it is not the usual one.
pub fn host_of(url: &Url) -> Option<String> {
    let host = url.host_str().filter(|host| !host.is_empty())?;
    let host = url.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"));
    Some(match host.strip_prefix("www.").unwrap_or(&host) {
        // Shows the same models as civitai.com, but has no interface of its own.
        "civitai.com" | "civitai.green" => "civitai.com".into(),
        "civitai.red" => "civitai.red".into(),
        _ => host,
    })
}

/// Reduces what the user typed or pasted to a host name.
pub fn normalize(input: &str) -> Result<String, String> {
    let input = input.trim();
    let url = parse_address(input)
        .ok_or_else(|| format!("\"{input}\" is not a web address. Enter one like civitai.com."))?;
    if url.scheme() != "https" && !is_local(&url) {
        return Err("Only addresses that start with https:// can be added.".into());
    }
    host_of(&url).ok_or_else(|| "The address has no host name.".into())
}

/// Accepts addresses with and without `https://`.
pub fn parse_address(input: &str) -> Option<Url> {
    let url = if input.contains("://") {
        Url::parse(input)
    } else {
        Url::parse(&format!("https://{input}"))
    };
    url.ok().filter(|url| matches!(url.scheme(), "http" | "https"))
}

pub fn is_built_in(host: &str) -> bool {
    BUILT_IN_HOSTS.contains(&host)
}

/// The keys in `ProjectPaths::keys_file`.
pub struct Keys {
    file: PathBuf,
    keys: BTreeMap<String, Secret>,
}

impl Keys {
    /// An unreadable file counts as empty. The second value then explains that to the user.
    pub fn load(file: PathBuf) -> (Self, Option<String>) {
        let read = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).ok(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(BTreeMap::new()),
            Err(_) => None,
        };
        let problem = read.is_none().then(|| {
            "The saved API keys could not be read. Enter them again in Settings.".to_owned()
        });
        (Self { file, keys: read.unwrap_or_default() }, problem)
    }

    pub fn get(&self, host: &str) -> Option<&Secret> {
        self.keys.get(host)
    }

    /// `None` deletes the key. The built-in hosts share theirs.
    pub fn set(&mut self, host: &str, key: Option<Secret>) -> io::Result<()> {
        let mut keys = self.keys.clone();
        let hosts = if is_built_in(host) { BUILT_IN_HOSTS.to_vec() } else { vec![host] };
        for host in hosts {
            match &key {
                Some(key) => keys.insert(host.to_owned(), key.clone()),
                None => keys.remove(host),
            };
        }
        if keys != self.keys {
            self.save(&keys)?;
            self.keys = keys;
        }
        Ok(())
    }

    fn save(&self, keys: &BTreeMap<String, Secret>) -> io::Result<()> {
        let temporary = self.file.with_extension("json.part");
        files::remove(&temporary)?;
        let mut options = OpenOptions::new();
        let mut file = options.write(true).create_new(true).mode(0o600).open(&temporary)?;
        file.write_all(&serde_json::to_vec(keys)?)?;
        file.sync_all()?;
        std::fs::rename(temporary, &self.file)
    }
}

/// Removes surrounding spaces. Fails for text that cannot be a key.
pub fn clean_key(key: Secret) -> Result<Option<Secret>, String> {
    let text = key.0.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.len() > 500 || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("This is not an API key. Copy the key again without other text.".into());
    }
    Ok(Some(Secret(text.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn addresses_are_reduced_to_the_host() {
        for (input, expected) in [
            (" civitai.com ", "civitai.com"),
            ("https://Example.org/models/5?x=1", "example.org"),
            ("https://user:secret@example.org:8443/", "example.org:8443"),
            ("https://example.org:443", "example.org"),
            ("www.civitai.com", "civitai.com"),
            ("https://civitai.green/", "civitai.com"),
            ("http://127.0.0.1:81/x", "127.0.0.1:81"),
            ("http://[::1]:81", "[::1]:81"),
            ("localhost:81", "localhost:81"),
        ] {
            assert_eq!(normalize(input).as_deref(), Ok(expected), "{input}");
        }
        for input in ["", "a b", "http://example.org", "ftp://example.org", "https://", "file:///x"]
        {
            assert!(normalize(input).is_err(), "{input}");
        }
        assert_eq!(base_url("127.0.0.1:81"), "http://127.0.0.1:81");
        assert_eq!(base_url("127.0.0.1.example.org"), "https://127.0.0.1.example.org");
    }

    #[test]
    fn keys_are_saved_for_their_host_and_only_the_user_can_read_them() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("keys.json");
        let (mut keys, problem) = Keys::load(file.clone());
        assert_eq!(problem, None);
        let key = |text: &str| Some(Secret(text.into()));
        keys.set("civitai.red", key("shared")).unwrap();
        keys.set("example.org", key("own")).unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);

        let (mut keys, _) = Keys::load(file.clone());
        assert_eq!(keys.get("civitai.com"), key("shared").as_ref());
        assert_eq!(keys.get("example.org"), key("own").as_ref());
        assert_eq!(keys.get("example.org:8443"), None);
        keys.set("civitai.com", None).unwrap();
        assert_eq!(keys.get("civitai.red"), None);
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);

        std::fs::write(&file, "{broken").unwrap();
        let (keys, problem) = Keys::load(file);
        assert!(keys.get("example.org").is_none() && problem.is_some());
    }

    #[test]
    fn text_that_cannot_be_a_key_is_refused_without_repeating_it() {
        let clean = |text: &str| clean_key(Secret(text.into()));
        assert_eq!(clean(" abc\n"), Ok(Some(Secret("abc".into()))));
        assert_eq!(clean("  "), Ok(None));
        assert!(!clean("my key").unwrap_err().contains("my key"));
    }
}
