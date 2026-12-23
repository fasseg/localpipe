//! A panel that opens next to a button, above everything else.

use iced::advanced::widget::tree::Tree;
use iced::advanced::widget::{Operation, Widget};
use iced::advanced::{Clipboard, Layout, Shell, layout, mouse, overlay, renderer};
use iced::widget::Space;
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector};

const GAP: f32 = 4.0;
/// Distance to the edge of the window.
const MARGIN: f32 = 8.0;

pub struct Popover<'a, Message> {
    anchor: Element<'a, Message>,
    /// Stays in the tree while it is closed, so that opening does not disturb the button.
    panel: Element<'a, Message>,
    /// Sent when the user clicks somewhere else. `None` while the panel is closed.
    on_close: Option<Message>,
    align_right: bool,
}

/// `panel` is only shown if there is one. It should have a fixed width and a maximum height.
pub fn popover<'a, Message: Clone + 'a>(
    anchor: impl Into<Element<'a, Message>>,
    panel: Option<Element<'a, Message>>,
    on_close: Message,
) -> Popover<'a, Message> {
    let on_close = panel.is_some().then_some(on_close);
    let panel = panel.unwrap_or_else(|| Space::new().into());
    Popover { anchor: anchor.into(), panel, on_close, align_right: false }
}

impl<Message> Popover<'_, Message> {
    /// Lines up the right edges instead of the left ones.
    pub fn align_right(mut self) -> Self {
        self.align_right = true;
        self
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Popover<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.anchor), Tree::new(&self.panel)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.anchor, &self.panel]);
    }

    fn size(&self) -> Size<Length> {
        self.anchor.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.anchor.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.anchor.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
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
        self.anchor.as_widget_mut().update(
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
        let anchor = self.anchor.as_widget();
        anchor.draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let anchor = self.anchor.as_widget();
        anchor.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let [anchor_tree, panel_tree] = &mut tree.children[..] else { return None };
        let Some(on_close) = &self.on_close else {
            // Tooltips of the button.
            let anchor = self.anchor.as_widget_mut();
            return anchor.overlay(anchor_tree, layout, renderer, viewport, translation);
        };
        Some(overlay::Element::new(Box::new(Panel {
            content: &mut self.panel,
            tree: panel_tree,
            anchor: layout.bounds() + translation,
            on_close,
            align_right: self.align_right,
        })))
    }
}

impl<'a, Message: Clone + 'a> From<Popover<'a, Message>> for Element<'a, Message> {
    fn from(popover: Popover<'a, Message>) -> Self {
        Self::new(popover)
    }
}

struct Panel<'a, 'b, Message> {
    content: &'b mut Element<'a, Message>,
    tree: &'b mut Tree,
    anchor: Rectangle,
    on_close: &'b Message,
    align_right: bool,
}

impl<Message: Clone> overlay::Overlay<Message, Theme, Renderer> for Panel<'_, '_, Message> {
    fn layout(&mut self, renderer: &Renderer, window: Size) -> layout::Node {
        let above = self.anchor.y - GAP - MARGIN;
        let below = window.height - self.anchor.y - self.anchor.height - GAP - MARGIN;
        let mut measure = |height: f32| {
            let room = Size::new(window.width - 2.0 * MARGIN, height.max(0.0));
            let limits = layout::Limits::new(Size::ZERO, room);
            self.content.as_widget_mut().layout(self.tree, renderer, &limits)
        };
        let mut node = measure(below.max(above));
        let opens_below = node.size().height <= below || below >= above;
        if opens_below && node.size().height > below {
            node = measure(below);
        }
        let size = node.size();
        let x = if self.align_right {
            self.anchor.x + self.anchor.width - size.width
        } else {
            self.anchor.x
        };
        let x = x.min(window.width - size.width - MARGIN).max(MARGIN);
        let y = if opens_below {
            self.anchor.y + self.anchor.height + GAP
        } else {
            self.anchor.y - GAP - size.height
        };
        node.move_to(Point::new(x, y))
    }

    fn operate(&mut self, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.content.as_widget_mut().operate(self.tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let bounds = layout.bounds();
        self.content
            .as_widget_mut()
            .update(self.tree, event, layout, cursor, renderer, clipboard, shell, &bounds);
        let pressed = matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_)));
        let scrolled = matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. }));
        if pressed && !cursor.is_over(bounds) {
            shell.publish(self.on_close.clone());
        }
        // Nothing below the panel may react to it.
        if pressed || (scrolled && cursor.is_over(bounds)) {
            shell.capture_event();
        }
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let bounds = layout.bounds();
        self.content.as_widget().draw(self.tree, renderer, theme, style, layout, cursor, &bounds);
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let bounds = layout.bounds();
        let content = self.content.as_widget();
        let interaction = content.mouse_interaction(self.tree, layout, cursor, &bounds, renderer);
        // `None` would show the pointer of what lies below the panel.
        if cursor.is_over(bounds) { interaction.max(mouse::Interaction::Idle) } else { interaction }
    }

    fn overlay<'c>(
        &'c mut self,
        layout: Layout<'c>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'c, Message, Theme, Renderer>> {
        let bounds = layout.bounds();
        let content = self.content.as_widget_mut();
        content.overlay(self.tree, layout, renderer, &bounds, Vector::ZERO)
    }
}
