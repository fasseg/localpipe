//! The sites that offer models, their keys, and the forms to change them.

use lp_core::api::Command;
use lp_core::{HostInfo, Secret};

#[derive(Debug, Clone)]
pub enum Message {
    /// Opens or closes the key field of a host.
    EditKey(Option<String>),
    /// Wrapped so that the key cannot end up in a log.
    Key(Secret),
    SaveKey,
    DeleteKey(String),
    ShowAdd(bool),
    NewHost(String),
    NewKey(Secret),
    Add,
}

/// A key while it is being typed. Emptied as soon as it is sent.
pub struct Typed(Secret);

impl Default for Typed {
    fn default() -> Self {
        Self(Secret(String::new()))
    }
}

impl Typed {
    fn take(&mut self) -> Option<Secret> {
        let key = std::mem::take(self).0.0.trim().to_owned();
        (!key.is_empty()).then_some(Secret(key))
    }

    pub fn text(&self) -> &str {
        &self.0.0
    }
}

#[derive(Default)]
pub struct Hosts {
    pub list: Vec<HostInfo>,
    /// The host whose key is being entered.
    pub editing: Option<String>,
    pub key: Typed,
    pub adding: bool,
    pub new_host: String,
    pub new_key: Typed,
    /// The host that the backend is checking.
    pub checking: Option<String>,
    pub error: Option<String>,
}

impl Hosts {
    pub fn update(&mut self, message: Message) -> Option<Command> {
        match message {
            Message::EditKey(host) => {
                self.key = Typed::default();
                self.editing = host;
            }
            Message::Key(key) => self.key = Typed(key),
            Message::SaveKey => {
                let key = Some(self.key.take()?);
                return Some(Command::SetHostKey { host: self.editing.take()?, key });
            }
            Message::DeleteKey(host) => {
                self.editing = None;
                self.key = Typed::default();
                return Some(Command::SetHostKey { host, key: None });
            }
            Message::ShowAdd(open) => {
                let list = std::mem::take(&mut self.list);
                *self = Self { list, adding: open, ..Self::default() };
            }
            Message::NewHost(host) => {
                self.new_host = host;
                self.error = None;
            }
            Message::NewKey(key) => self.new_key = Typed(key),
            Message::Add => return self.add(),
        }
        None
    }

    fn add(&mut self) -> Option<Command> {
        if self.checking.is_some() {
            return None;
        }
        let host = match host_name(&self.new_host) {
            Ok(host) => host,
            Err(problem) => {
                self.error = Some(problem.into());
                return None;
            }
        };
        self.error = None;
        self.checking = Some(host.clone());
        Some(Command::AddHost { host, key: self.new_key.take() })
    }

    pub fn checked(&mut self, result: Result<(), String>) {
        // Only one is checked at a time.
        if self.checking.is_none() {
            return;
        }
        self.checking = None;
        match result {
            Ok(()) => (self.adding, self.new_host) = (false, String::new()),
            Err(problem) => self.error = Some(problem),
        }
    }

    pub fn has_key(&self, host: &str) -> bool {
        self.list.iter().any(|known| known.host == host && known.has_key)
    }

    /// Hosts that a search asks.
    pub fn searched(&self) -> impl Iterator<Item = &str> {
        let searched = self.list.iter().filter(|host| host.enabled && host.searchable);
        searched.map(|host| host.host.as_str())
    }
}

/// The host name in what a person might type or paste.
fn host_name(text: &str) -> Result<String, &'static str> {
    let text = text.trim().to_lowercase();
    if text.starts_with("http://") {
        return Err("Only addresses with https are supported.");
    }
    let host = text.trim_start_matches("https://").split('/').next().unwrap_or_default();
    let name = host.split(':').next().unwrap_or_default();
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':');
    if name.is_empty() || !name.contains('.') || !host.chars().all(allowed) {
        return Err("Enter a host name, for example models.example.org");
    }
    Ok(host.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_addresses_become_host_names() {
        let host = |text| host_name(text).ok();
        assert_eq!(host(" https://Models.Example.org/a?q=b "), Some("models.example.org".into()));
        assert_eq!(host("example.org:8443"), Some("example.org:8443".into()));
        for wrong in ["", "http://example.org", "localhost", "a b.org", "me@example.org"] {
            assert_eq!(host(wrong), None, "{wrong}");
        }
    }
}
