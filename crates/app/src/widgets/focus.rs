//! Keyboard focus. iced's buttons, togglers and sliders cannot take focus themselves.

use iced::advanced::widget::operation::{self, Focusable, Operation, Outcome, Scrollable};
use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::widget::{Id, operate};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{self, Key, key::Named};
use iced::widget::operation::AbsoluteOffset;
use iced::{Color, Element, Event, Length, Rectangle, Renderer, Size, Task, Theme, Vector, border};

use crate::theme::{color, radius};

/// Makes `content` reachable with Tab and draws a ring around it while it has focus.
pub struct Focus<'a, Message> {
    content: Element<'a, Message>,
    id: Option<Id>,
    radius: f32,
    on_key: Option<Box<dyn Fn(Named) -> Option<Message> + 'a>>,
}

impl<'a, Message: Clone + 'a> Focus<'a, Message> {
    /// `on_key` maps a key press to a message. Without it the content is skipped, as disabled
    /// controls should be.
    pub fn new(
        content: impl Into<Element<'a, Message>>,
        on_key: Option<impl Fn(Named) -> Option<Message> + 'a>,
    ) -> Self {
        Self {
            content: content.into(),
            id: None,
            radius: radius::M,
            on_key: on_key.map(|f| Box::new(f) as Box<_>),
        }
    }

    /// Enter and Space send `message`.
    pub fn press(content: impl Into<Element<'a, Message>>, message: Option<Message>) -> Self {
        let on_key = message.map(|message| {
            move |key| matches!(key, Named::Enter | Named::Space).then(|| message.clone())
        });
        Self::new(content, on_key)
    }

    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }
}

#[derive(Default)]
struct State {
    focused: bool,
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn focus(&mut self) {
        self.focused = true;
    }
    fn unfocus(&mut self) {
        self.focused = false;
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Focus<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if self.on_key.is_some() {
            let state = tree.state.downcast_mut::<State>();
            operation.focusable(self.id.as_ref(), layout.bounds(), state);
        }
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        if self.on_key.is_none() {
            state.focused = false;
        }
        if state.focused {
            match event {
                Event::Mouse(mouse::Event::ButtonPressed(_)) => {
                    state.focused = false;
                    shell.request_redraw();
                }
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: Key::Named(key),
                    modifiers,
                    ..
                }) if modifiers.is_empty() => {
                    if let Some(message) = self.on_key.as_ref().and_then(|f| f(*key)) {
                        shell.publish(message);
                        shell.capture_event();
                        return;
                    }
                }
                _ => {}
            }
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        if tree.state.downcast_ref::<State>().focused {
            let ring = renderer::Quad {
                bounds: layout.bounds().expand(3.0),
                border: border::rounded(self.radius + 3.0).width(2).color(color::FOCUS),
                ..Default::default()
            };
            renderer::Renderer::fill_quad(renderer, ring, Color::TRANSPARENT);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<Focus<'a, Message>> for Element<'a, Message> {
    fn from(focus: Focus<'a, Message>) -> Self {
        Self::new(focus)
    }
}

/// Keeps keyboard and mouse away from the page while a dialog covers it.
pub struct Inert<'a, Message> {
    content: Element<'a, Message>,
    active: bool,
}

pub fn inert<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    active: bool,
) -> Element<'a, Message> {
    Element::new(Inert { content: content.into(), active })
}

impl<Message> Widget<Message, Theme, Renderer> for Inert<'_, Message> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if self.active {
            // Whatever had focus must not react to keys typed into the dialog.
            let mut unfocus = operation::focusable::unfocus::<()>();
            self.content.as_widget_mut().operate(tree, layout, renderer, &mut unfocus);
        } else {
            self.content.as_widget_mut().operate(tree, layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let input = matches!(event, Event::Keyboard(_) | Event::Mouse(_) | Event::InputMethod(_));
        if self.active && input {
            return;
        }
        let cursor = if self.active { mouse::Cursor::Unavailable } else { cursor };
        self.content
            .as_widget_mut()
            .update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let cursor = if self.active { mouse::Cursor::Unavailable } else { cursor };
        self.content.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.active {
            return mouse::Interaction::None;
        }
        self.content.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        if self.active {
            return None;
        }
        self.content.as_widget_mut().overlay(tree, layout, renderer, viewport, translation)
    }
}

/// Moves focus to the next or previous control and scrolls it into view.
pub fn move_focus<Message: Send + 'static>(backwards: bool) -> Task<Message> {
    let moved = if backwards {
        iced::widget::operation::focus_previous()
    } else {
        iced::widget::operation::focus_next()
    };
    moved.chain(reveal_focused())
}

pub fn reveal_focused<Message: Send + 'static>() -> Task<Message> {
    operate(FindFocused::default())
        .then(|(area, distance)| operate(ScrollArea { area, seen: 0, distance }))
}

/// Finds which scroll area holds the focused control and how far it has to move.
#[derive(Default)]
pub struct FindFocused {
    areas: Vec<(Rectangle, f32)>,
    found: Option<(usize, f32)>,
}

impl Operation<(usize, f32)> for FindFocused {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<(usize, f32)>)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        _: Option<&Id>,
        bounds: Rectangle,
        _: Rectangle,
        translation: Vector,
        _: &mut dyn Scrollable,
    ) {
        self.areas.push((bounds, translation.y));
    }

    fn focusable(&mut self, _: Option<&Id>, control: Rectangle, state: &mut dyn Focusable) {
        const MARGIN: f32 = 12.0;
        if !state.is_focused() {
            return;
        }
        let holds = |area: &Rectangle| {
            (area.x..area.x + area.width).contains(&control.center_x()) && control.y >= area.y
        };
        let Some(index) = self.areas.iter().rposition(|(area, _)| holds(area)) else { return };
        let (area, scrolled) = self.areas[index];
        let top = control.y - scrolled - area.y - MARGIN;
        let bottom = top + control.height + 2.0 * MARGIN - area.height;
        if top < 0.0 {
            self.found = Some((index, top));
        } else if bottom > 0.0 {
            self.found = Some((index, bottom));
        }
    }

    fn finish(&self) -> Outcome<(usize, f32)> {
        self.found.map_or(Outcome::None, Outcome::Some)
    }
}

struct ScrollArea {
    area: usize,
    seen: usize,
    distance: f32,
}

impl<T> Operation<T> for ScrollArea {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        _: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        _: Vector,
        state: &mut dyn Scrollable,
    ) {
        if self.seen == self.area {
            state.scroll_by(AbsoluteOffset { x: 0.0, y: self.distance }, bounds, content);
        }
        self.seen += 1;
    }
}
