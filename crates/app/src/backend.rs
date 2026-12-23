//! Runs the backend on its own thread and feeds its events to iced.

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use iced::Subscription;
use iced::futures::{Stream, StreamExt, stream};
use lp_core::api::{BackendLink, Command, Event, UiLink, link};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::state::Message;

pub struct Backend {
    thread: JoinHandle<()>,
}

impl Backend {
    /// `run` gets its own runtime, because iced's runtime ends before the backend has stopped.
    pub fn spawn<F>(
        run: impl FnOnce(BackendLink) -> F + Send + 'static,
    ) -> std::io::Result<(Self, UiLink)>
    where
        F: Future<Output = ()>,
    {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("backend")
            .enable_all()
            .build()?;
        let (ui, backend) = link();
        let thread = std::thread::Builder::new()
            .name("backend".into())
            .spawn(move || runtime.block_on(run(backend)))?;
        Ok((Self { thread }, ui))
    }

    /// Call after the UI has dropped its link.
    pub fn wait(self, limit: Duration) {
        let end = Instant::now() + limit;
        while !self.thread.is_finished() {
            if Instant::now() > end {
                tracing::warn!("the backend did not stop in time");
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Lets the event receiver move into the subscription, which iced starts exactly once.
#[derive(Clone)]
pub struct Inbox(Arc<Mutex<Option<UnboundedReceiver<Event>>>>);

impl Hash for Inbox {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "backend inbox".hash(state);
    }
}

impl Inbox {
    pub fn split(link: UiLink) -> (UnboundedSender<Command>, Self) {
        (link.commands, Self(Arc::new(Mutex::new(Some(link.events)))))
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run_with(self.clone(), |inbox| {
            let events = inbox.0.lock().ok().and_then(|mut slot| slot.take());
            stream::iter(events).flat_map(messages)
        })
    }
}

/// Everything that is already waiting becomes one message, so bursts cost one redraw.
fn messages(events: UnboundedReceiver<Event>) -> impl Stream<Item = Message> {
    stream::unfold(Some(events), |events| async {
        let mut events = events?;
        let Some(first) = events.recv().await else {
            return Some((Message::BackendClosed, None));
        };
        let mut batch = vec![first];
        while let Ok(event) = events.try_recv() {
            batch.push(event);
        }
        Some((Message::Backend(batch), Some(events)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::executor::block_on;
    use lp_core::api::SetupState;

    #[test]
    fn bursts_become_one_message_and_the_end_is_reported() {
        let (backend, ui) = Backend::spawn(|link| async move {
            for line in ["a", "b", "c"] {
                link.events.send(Event::SetupLog(line.into())).unwrap();
            }
            link.events.send(Event::Setup(SetupState::Idle)).unwrap();
        })
        .unwrap();
        backend.wait(Duration::from_secs(5));
        let received: Vec<Message> = block_on(messages(ui.events).collect());
        assert!(
            matches!(&received[..], [Message::Backend(batch), Message::BackendClosed] if batch.len() == 4)
        );
    }
}
