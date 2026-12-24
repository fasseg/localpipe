//! Agents on other computers, which connect while the app is open. The settings say whether and
//! where; the listener itself is in [`crate::mcp::remote`].

use std::net::SocketAddr;
use std::path::PathBuf;

use lp_core::api::Command;
use lp_core::{RemoteAgents, Settings};

use super::{Effect, Screen, State};
use crate::mcp::remote::{Status, Wanted};

#[derive(Debug, Clone)]
pub enum Message {
    Enable(bool),
    /// While it is being typed.
    Address(String),
    SaveAddress,
    PickFolder,
    Folder(Option<PathBuf>),
    CopyCommand,
    /// How the listener is doing.
    Is(Status),
}

#[derive(Default)]
pub struct Form {
    /// What was typed and is not saved yet.
    pub address: Option<String>,
    /// `None` until the listener has said something.
    pub status: Option<Status>,
}

impl Form {
    /// The typed address if it can be used.
    pub fn typed(&self) -> Option<SocketAddr> {
        let address: SocketAddr = self.address.as_ref()?.trim().parse().ok()?;
        // The system would choose a different port each time.
        (address.port() != 0).then_some(address)
    }
}

impl State {
    pub(super) fn update_remote_agents(&mut self, message: Message, effects: &mut Vec<Effect>) {
        let current = self.settings.remote_agents.clone();
        match message {
            Message::Enable(enabled) => {
                self.save_remote_agents(RemoteAgents { enabled, ..current }, effects);
            }
            Message::Address(text) => {
                self.remote_agents.address =
                    (text.trim() != current.address.to_string()).then_some(text);
            }
            Message::SaveAddress => {
                if let Some(address) = self.remote_agents.typed() {
                    self.remote_agents.address = None;
                    self.save_remote_agents(RemoteAgents { address, ..current }, effects);
                }
            }
            Message::PickFolder => {
                effects.push(Effect::PickAgentsFolder(current.folder));
            }
            Message::Folder(folder) => {
                self.save_remote_agents(RemoteAgents { folder, ..current }, effects);
            }
            Message::CopyCommand => {
                if let Some(Status::Open(door)) = &self.remote_agents.status {
                    effects.push(Effect::Copy(door.command()));
                }
            }
            // The last words of a listener that is not wanted any more do not count.
            Message::Is(status) if self.remote_agents().is_some() => {
                self.remote_agents.status = Some(status);
            }
            Message::Is(_) => {}
        }
    }

    fn save_remote_agents(&mut self, remote_agents: RemoteAgents, effects: &mut Vec<Effect>) {
        if remote_agents == self.settings.remote_agents {
            return;
        }
        self.remote_agents.status = None;
        self.settings = Settings { remote_agents, ..self.settings.clone() };
        effects.push(Effect::Send(Command::UpdateSettings(self.settings.clone())));
    }

    /// What to listen for right now.
    pub fn remote_agents(&self) -> Option<Wanted> {
        let RemoteAgents { enabled, address, folder } = self.settings.remote_agents.clone();
        // Before the app has the library, the settings are not known, and nobody could answer.
        let is_open = self.screen == Screen::Main && !self.closing;
        let wanted = Wanted { paths: self.paths.clone(), address, folder };
        (is_open && enabled && self.settings.agents).then_some(wanted)
    }
}
