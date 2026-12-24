//! Connects the state to iced: subscriptions, effects and the root view.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{Element, Event, Subscription, Task, event, window};
use lp_core::api::{Command, link};
use lp_core::{Catalog, ProjectPaths};
use tokio::sync::mpsc::UnboundedSender;

use crate::backend::Inbox;
use crate::mcp::remote;
use crate::state::remote_agents;
use crate::state::studio;
use crate::state::workflow::Templates;
use crate::state::{Message, Page, Press, Screen, State};
use crate::{effects, view};

pub struct App {
    pub state: State,
    commands: UnboundedSender<Command>,
    inbox: Inbox,
    /// The library is a simulated one, which nobody else can use.
    demo: bool,
}

impl App {
    pub fn new(mut state: State, commands: UnboundedSender<Command>, inbox: Inbox) -> Self {
        state.now = now();
        Self { state, commands, inbox, demo: false }
    }

    pub fn in_demo(self, demo: bool) -> Self {
        Self { demo, ..self }
    }

    /// Shows only an error message.
    pub fn failed(reason: String) -> Self {
        let (catalog, templates) = (Catalog::default(), Templates::default());
        let mut state = State::new(ProjectPaths::new(""), catalog, templates, Ok(Vec::new()));
        state.screen = Screen::Fatal(reason);
        let (commands, inbox) = Inbox::split(link().0);
        Self::new(state, commands, inbox)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        // The clock only ticks while it is needed, so refresh it for everything else.
        self.state.now = now();
        let effects = self.state.update(message);
        Task::batch(
            effects
                .into_iter()
                .map(|effect| effects::run(effect, &self.commands, &self.state.paths)),
        )
    }

    pub fn view(&self) -> Element<'_, Message> {
        view::root(&self.state)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let clock = if self.state.needs_clock() {
            iced::time::every(Duration::from_secs(1)).map(|_| Message::Tick(now()))
        } else {
            Subscription::none()
        };
        // Asks for a frame after each one, so only while something moves.
        let frames = if self.state.needs_frames() {
            window::frames().map(|now| Message::Studio(studio::Message::Frame(now)))
        } else {
            Subscription::none()
        };
        // Listens as long as it is subscribed, and starts again whenever the choices change.
        let agents = match self.state.remote_agents().filter(|_| !self.demo) {
            Some(wanted) => Subscription::run_with(wanted, |wanted| remote::listen(wanted.clone()))
                .map(|status| Message::RemoteAgents(remote_agents::Message::Is(status))),
            None => Subscription::none(),
        };
        let events = event::listen_with(on_event);
        Subscription::batch([self.inbox.subscription(), events, clock, frames, agents])
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn on_event(event: Event, status: event::Status, _: window::Id) -> Option<Message> {
    match event {
        Event::Window(window::Event::CloseRequested) => Some(Message::CloseRequested),
        // Only some window systems send this, so there is always another way.
        Event::Window(window::Event::FileDropped(path)) => Some(Message::Dropped(path)),
        Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
            Some(Message::Modifiers(modifiers))
        }
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, repeat, .. }) => {
            let message = shortcut(&key, modifiers, status)?;
            // Holding a key down moves on, but must not trigger an action again and again.
            (!repeat || matches!(message, Message::Press(_))).then_some(message)
        }
        _ => None,
    }
}

pub fn shortcut(key: &Key, modifiers: Modifiers, status: event::Status) -> Option<Message> {
    let free = status == event::Status::Ignored;
    let press = |press| free.then_some(Message::Press(press));
    match key.as_ref() {
        // Works even while the prompt editor has focus.
        Key::Named(Named::Escape) => Some(Message::Escape),
        Key::Named(Named::Enter) if modifiers.control() && free => Some(Message::Generate),
        Key::Named(Named::Tab) if !modifiers.control() && !modifiers.alt() => {
            Some(Message::MoveFocus { backwards: modifiers.shift() })
        }
        Key::Character(digit) if modifiers.control() && digit.parse::<usize>().is_ok() => {
            let index = digit.parse::<usize>().ok()?.checked_sub(1)?;
            Page::ALL.get(index).copied().map(Message::Go)
        }
        Key::Character(letter) if modifiers.control() => match letter {
            "z" | "Z" if modifiers.shift() => press(Press::Redo),
            "z" => press(Press::Undo),
            "y" => press(Press::Redo),
            "a" => press(Press::SelectAll),
            _ => None,
        },
        Key::Named(Named::ArrowLeft) if modifiers.shift() => press(Press::Turn(-1, 0)),
        Key::Named(Named::ArrowRight) if modifiers.shift() => press(Press::Turn(1, 0)),
        Key::Named(Named::ArrowUp) if modifiers.shift() => press(Press::Turn(0, -1)),
        Key::Named(Named::ArrowDown) if modifiers.shift() => press(Press::Turn(0, 1)),
        Key::Named(Named::ArrowLeft) => press(Press::Left),
        Key::Named(Named::ArrowRight) => press(Press::Right),
        Key::Named(Named::ArrowUp) => press(Press::Up),
        Key::Named(Named::ArrowDown) => press(Press::Down),
        Key::Named(Named::Delete) => press(Press::Delete),
        Key::Character("[") => press(Press::Smaller),
        Key::Character("]") => press(Press::Larger),
        Key::Character("+" | "=") => press(Press::ZoomIn),
        Key::Character("-") => press(Press::ZoomOut),
        Key::Character("0") => press(Press::ZoomFit),
        _ => None,
    }
}
