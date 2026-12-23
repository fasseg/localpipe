//! Searching Civitai and compatible hosts.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{AddonKind, AddonSource, Family};

/// Both offer the same interface and accept the same key.
pub const BUILT_IN_HOSTS: [&str; 2] = ["civitai.com", "civitai.red"];

/// Where catalogue models come from. It can have a key like the others but is not searched.
pub const CATALOG_HOST: &str = "huggingface.co";

/// A host in the settings. Its key is stored elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSetting {
    /// Host name, with a port if it is not 443.
    pub host: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub host: String,
    pub enabled: bool,
    /// Can be switched off but not removed.
    pub built_in: bool,
    pub has_key: bool,
    /// False for [`CATALOG_HOST`].
    pub searchable: bool,
}

/// An API key. Never logged, stored in the database or sent back to the UI.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OnlineSort {
    #[default]
    MostDownloaded,
    HighestRated,
    Newest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineQuery {
    pub kind: AddonKind,
    pub text: String,
    /// Only these families. Must not be empty.
    pub families: Vec<Family>,
    pub sort: OnlineSort,
    /// `None` searches every enabled host.
    pub host: Option<String>,
}

/// Where each host's next page starts. Hosts without more results are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnlineCursor(pub BTreeMap<String, String>);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OnlinePage {
    pub models: Vec<OnlineModel>,
    /// `None` on the last page.
    pub next: Option<OnlineCursor>,
    /// Results left out because of their adult rating.
    pub hidden: u32,
    /// Hosts that did not answer, with a sentence for the user.
    pub problems: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OnlineModel {
    pub host: String,
    pub id: u64,
    pub kind: AddonKind,
    pub name: String,
    pub creator: Option<String>,
    /// Plain text, shortened.
    pub description: String,
    pub tags: Vec<String>,
    pub downloads: u64,
    pub adult: bool,
    pub sell_images: Option<bool>,
    /// Newest first, only those with a file this app can use. Never empty.
    pub versions: Vec<OnlineVersion>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OnlineVersion {
    pub id: u64,
    pub name: String,
    pub family: Family,
    pub trigger_words: Vec<String>,
    pub file_name: String,
    pub size: u64,
    /// Lower case. Files without one are left out.
    pub sha256: String,
    /// Can only be downloaded after paying on the website.
    pub paid: bool,
    pub previews: Vec<OnlineImage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineImage {
    pub url: String,
    pub width: u32,
    pub height: u32,
}

impl OnlineModel {
    pub fn source(&self, version: &OnlineVersion) -> AddonSource {
        AddonSource { host: self.host.clone(), model: self.id, version: version.id }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_does_not_show_up_in_debug_output() {
        assert_eq!(format!("{:?}", Secret("abc123".into())), "Secret(..)");
    }
}
