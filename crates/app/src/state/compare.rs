//! Two pictures at the same place and zoom.

use std::borrow::Cow;

use lp_core::JobId;

use super::zoom::Zoom;

#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    /// Relative to the library.
    pub path: String,
    pub name: Cow<'static, str>,
    /// `None` for imported pictures, whose size is not known before they are loaded.
    pub size: Option<(u32, u32)>,
    /// What to say about it instead of how it was made.
    pub about: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Divider,
    SideBySide,
}

#[derive(Debug, Clone)]
pub enum Message {
    Layout(Layout),
    Divider(f32),
    Zoom(Zoom),
    /// Compares with another picture instead.
    With(Shot),
    Swap,
    Close,
}

pub struct Compare {
    pub before: Shot,
    pub after: Shot,
    pub layout: Layout,
    /// Position of the divider as a fraction of the picture's width.
    pub divider: f32,
    pub zoom: Zoom,
    /// The jobs whose pictures can take part. `None` offers the latest results.
    pub among: Option<Vec<JobId>>,
}

impl Compare {
    pub fn new(before: Shot, after: Shot) -> Self {
        let (layout, zoom) = (Layout::Divider, Zoom::default());
        Self { before, after, layout, divider: 0.5, zoom, among: None }
    }

    /// Everything but [`Message::Close`].
    pub fn update(&mut self, message: Message) {
        match message {
            Message::Layout(layout) => self.layout = layout,
            Message::Divider(at) => self.divider = at.clamp(0.0, 1.0),
            Message::Zoom(zoom) => self.zoom = zoom,
            Message::With(shot) => self.before = shot,
            Message::Swap => std::mem::swap(&mut self.before, &mut self.after),
            Message::Close => {}
        }
    }
}
