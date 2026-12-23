//! Shows pictures that can be zoomed and moved: one alone, two behind a divider, two side by
//! side, or one with a brush to paint a mask.

use iced::advanced::widget::Widget;
use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, image, layout, mouse, renderer};
use iced::keyboard::{self, Modifiers};
use iced::mouse::{Button, ScrollDelta};
use iced::time::{Duration, Instant};
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, border, touch,
};

use crate::state::images::Picture;
use crate::state::mask::{self, Mask};
use crate::state::zoom::Zoom;
use crate::theme::{color, radius};

const HANDLE: f32 = 34.0;
/// How close to the divider a press has to be to grab it.
const GRAB: f32 = 18.0;
const GAP: f32 = 12.0;
/// Side of a square on the checkerboard.
const CHECK: f32 = 16.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(350);

pub enum Content<'a> {
    One(&'a Picture),
    /// `before` is visible left of the divider.
    Divided {
        before: &'a Picture,
        after: &'a Picture,
        at: f32,
    },
    Beside {
        before: &'a Picture,
        after: &'a Picture,
    },
}

type OnMask<'a, Message> = Box<dyn Fn(mask::Message) -> Message + 'a>;

pub struct Stage<'a, Message> {
    content: Content<'a>,
    /// Size of the picture in its own pixels.
    natural: Size,
    zoom: Zoom,
    on_zoom: Box<dyn Fn(Zoom) -> Message + 'a>,
    on_divider: Option<Box<dyn Fn(f32) -> Message + 'a>>,
    brush: Option<(&'a Mask, OnMask<'a, Message>)>,
    checkered: bool,
}

impl<'a, Message> Stage<'a, Message> {
    pub fn new(
        content: Content<'a>,
        (width, height): (u32, u32),
        zoom: Zoom,
        on_zoom: impl Fn(Zoom) -> Message + 'a,
    ) -> Self {
        let natural = Size::new(width.max(1) as f32, height.max(1) as f32);
        Self {
            content,
            natural,
            zoom,
            on_zoom: Box::new(on_zoom),
            on_divider: None,
            brush: None,
            checkered: false,
        }
    }

    pub fn on_divider(mut self, on_divider: impl Fn(f32) -> Message + 'a) -> Self {
        self.on_divider = Some(Box::new(on_divider));
        self
    }

    pub fn brush(
        mut self,
        mask: &'a Mask,
        on_mask: impl Fn(mask::Message) -> Message + 'a,
    ) -> Self {
        self.brush = Some((mask, Box::new(on_mask)));
        self
    }

    /// Draws a checkerboard where the picture is transparent.
    pub fn checkered(mut self) -> Self {
        self.checkered = true;
        self
    }

    /// The part of the widget that shows the picture below `point`, or the first one.
    fn pane(&self, area: Rectangle, point: Option<Point>) -> Rectangle {
        if !matches!(self.content, Content::Beside { .. }) {
            return area;
        }
        let [left, right] = halves(area);
        if point.is_some_and(|point| point.x >= right.x) { right } else { left }
    }
}

fn halves(area: Rectangle) -> [Rectangle; 2] {
    let width = ((area.width - GAP) / 2.0).max(1.0);
    let left = Rectangle { width, ..area };
    [left, Rectangle { x: area.x + width + GAP, ..left }]
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Move,
    Divider,
    Paint,
}

#[derive(Default)]
struct State {
    drag: Option<(Drag, Point)>,
    modifiers: Modifiers,
    last_press: Option<(Instant, Point)>,
}

fn fraction(point: Point, place: Rectangle) -> (f32, f32) {
    ((point.x - place.x) / place.width, (point.y - place.y) / place.height)
}

impl<Message> Widget<Message, Theme, Renderer> for Stage<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let area = layout.bounds();
        let over = cursor.position_over(area);
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = *modifiers;
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let Some(at) = over else { return };
                let lines = match delta {
                    ScrollDelta::Lines { y, .. } => *y,
                    ScrollDelta::Pixels { y, .. } => *y / 60.0,
                };
                if lines == 0.0 {
                    return;
                }
                if let Some((_, on_mask)) =
                    self.brush.as_ref().filter(|_| !state.modifiers.command())
                {
                    let steps = if lines > 0.0 { 1 } else { -1 };
                    shell.publish(on_mask(mask::Message::Grow(steps)));
                } else {
                    let pane = self.pane(area, Some(at));
                    let by = 1.2_f32.powf(lines.clamp(-4.0, 4.0));
                    shell.publish((self.on_zoom)(self.zoom.zoomed(by, at, self.natural, pane)));
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let Some(at) = over else { return };
                self.press(state, *button, at, area, shell);
            }
            Event::Touch(touch::Event::FingerPressed { .. }) => {
                let Some(at) = over else { return };
                self.press(state, Button::Left, at, area, shell);
            }
            Event::Mouse(mouse::Event::CursorMoved { .. })
            | Event::Touch(touch::Event::FingerMoved { .. }) => {
                if self.brush.is_some() {
                    // The outline of the brush follows the pointer.
                    shell.request_redraw();
                }
                let (Some((drag, last)), Some(at)) = (state.drag, cursor.land().position()) else {
                    return;
                };
                let pane = self.pane(area, Some(last));
                let place = self.zoom.place(self.natural, pane);
                match drag {
                    Drag::Move => {
                        let zoom = self.zoom.moved(at - last, self.natural, pane);
                        shell.publish((self.on_zoom)(zoom));
                    }
                    Drag::Divider => {
                        if let Some(on_divider) = &self.on_divider {
                            shell.publish(on_divider(fraction(at, place).0));
                        }
                    }
                    Drag::Paint => {
                        if let Some((_, on_mask)) = &self.brush {
                            shell.publish(on_mask(mask::Message::Move(fraction(at, place))));
                        }
                    }
                }
                state.drag = Some((drag, at));
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(_))
            | Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }) => {
                let drag = state.drag.take();
                if let (Some((Drag::Paint, _)), Some((_, on_mask))) = (drag, &self.brush) {
                    shell.publish(on_mask(mask::Message::End));
                }
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let area = layout.bounds();
        let Some(clip) = area.intersection(viewport) else { return };
        match &self.content {
            Content::One(picture) => {
                let place = self.zoom.place(self.natural, area);
                // Layers cut off what sticks out. The software renderer needs them for that.
                if self.checkered
                    && let Some(visible) = place.intersection(&clip)
                {
                    renderer.with_layer(clip, |renderer| draw_checks(renderer, visible));
                }
                renderer.with_layer(clip, |renderer| {
                    draw(renderer, picture, place, clip);
                    if let Some((mask, _)) = &self.brush {
                        self.draw_mask(renderer, mask, place, clip);
                    }
                });
                if let Some((mask, _)) = &self.brush {
                    if tree.state.downcast_ref::<State>().drag.is_none_or(|(d, _)| d == Drag::Paint)
                        && let Some(at) = cursor.position_over(area)
                    {
                        draw_brush(renderer, mask, place, at, clip);
                    }
                }
            }
            Content::Divided { before, after, at } => {
                let place = self.zoom.place(self.natural, area);
                renderer.with_layer(clip, |renderer| draw(renderer, after, place, clip));
                let x = (place.x + place.width * at).clamp(area.x, area.x + area.width);
                let left = Rectangle { width: (x - clip.x).max(0.0), ..clip };
                if left.width >= 1.0 {
                    renderer.with_layer(left, |renderer| draw(renderer, before, place, left));
                }
                if let Some(visible) = place.intersection(&clip) {
                    renderer.with_layer(clip, |renderer| draw_divider(renderer, x, visible));
                }
            }
            Content::Beside { before, after } => {
                for (picture, half) in [before, after].into_iter().zip(halves(area)) {
                    if let Some(clip) = half.intersection(&clip) {
                        renderer.with_layer(clip, |renderer| {
                            draw(renderer, picture, self.zoom.place(self.natural, half), clip);
                        });
                    }
                }
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let area = layout.bounds();
        let state = tree.state.downcast_ref::<State>();
        let Some(at) = cursor.position_over(area) else { return mouse::Interaction::None };
        match state.drag {
            Some((Drag::Move, _)) => mouse::Interaction::Grabbing,
            Some((Drag::Divider, _)) => mouse::Interaction::ResizingHorizontally,
            _ if self.brush.is_some() => mouse::Interaction::Crosshair,
            _ if self.grabs_divider(at, area) => mouse::Interaction::ResizingHorizontally,
            _ if self.zoom.is_fit() => mouse::Interaction::None,
            _ => mouse::Interaction::Grab,
        }
    }
}

impl<Message> Stage<'_, Message> {
    fn grabs_divider(&self, at: Point, area: Rectangle) -> bool {
        let Content::Divided { at: divider, .. } = &self.content else { return false };
        let place = self.zoom.place(self.natural, area);
        let x = (place.x + place.width * divider).clamp(area.x, area.x + area.width);
        // There is nothing to move while the whole picture is visible, so every press counts.
        (at.x - x).abs() <= GRAB || self.zoom.is_fit()
    }

    fn press(
        &self,
        state: &mut State,
        button: Button,
        at: Point,
        area: Rectangle,
        shell: &mut Shell<'_, Message>,
    ) {
        let pane = self.pane(area, Some(at));
        let place = self.zoom.place(self.natural, pane);
        if let Some((_, on_mask)) = &self.brush
            && matches!(button, Button::Left | Button::Right)
        {
            let begin =
                mask::Message::Begin { at: fraction(at, place), erase: button == Button::Right };
            state.drag = Some((Drag::Paint, at));
            shell.publish(on_mask(begin));
            shell.capture_event();
            return;
        }
        if !matches!(button, Button::Left | Button::Middle) {
            return;
        }
        shell.capture_event();
        if let Some(on_divider) = self
            .on_divider
            .as_ref()
            .filter(|_| button == Button::Left && self.grabs_divider(at, area))
        {
            state.drag = Some((Drag::Divider, at));
            shell.publish(on_divider(fraction(at, place).0));
            return;
        }
        let now = Instant::now();
        let twice = state.last_press.is_some_and(|(time, point)| {
            now.duration_since(time) < DOUBLE_CLICK && point.distance(at) < 6.0
        });
        if twice && button == Button::Left {
            state.last_press = None;
            shell.publish((self.on_zoom)(self.zoom.toggled(at, self.natural, pane)));
            return;
        }
        state.last_press = Some((now, at));
        state.drag = Some((Drag::Move, at));
    }

    fn draw_mask(&self, renderer: &mut Renderer, mask: &Mask, place: Rectangle, clip: Rectangle) {
        let size = mask.size();
        let scale = Vector::new(place.width / size.0 as f32, place.height / size.1 as f32);
        for tile in mask.tiles() {
            let Some(overlay) = &tile.overlay else { continue };
            // Neighbours share their rounded edges, so no line shows between them.
            let edge = |x: u32, y: u32| {
                let x = (place.x + x as f32 * scale.x).round();
                Point::new(x, (place.y + y as f32 * scale.y).round())
            };
            let start = edge(tile.at.0, tile.at.1);
            let end = edge(tile.at.0 + tile.size.0, tile.at.1 + tile.size.1);
            let bounds = Rectangle::new(start, Size::new(end.x - start.x, end.y - start.y));
            if bounds.intersects(&clip) {
                let overlay = image::Image::new(overlay).snap(true);
                image::Renderer::draw_image(renderer, overlay, bounds, clip);
            }
        }
    }
}

fn draw(renderer: &mut Renderer, picture: &Picture, place: Rectangle, clip: Rectangle) {
    let Some(visible) = place.intersection(&clip) else { return };
    let mut picture = image::Image::new(&picture.handle).snap(true);
    // Rounded corners would look wrong where the picture is cut off.
    if visible == place {
        picture.border_radius = radius::S.into();
    }
    image::Renderer::draw_image(renderer, picture, place, visible);
}

fn draw_checks(renderer: &mut Renderer, area: Rectangle) {
    let quad = |bounds| renderer::Quad { bounds, ..Default::default() };
    renderer.fill_quad(quad(area), color::PANEL);
    let (columns, rows) = ((area.width / CHECK).ceil() as u32, (area.height / CHECK).ceil() as u32);
    for row in 0..rows {
        for column in (row % 2..columns).step_by(2) {
            let at = Point::new(area.x + column as f32 * CHECK, area.y + row as f32 * CHECK);
            if let Some(check) = Rectangle::new(at, Size::new(CHECK, CHECK)).intersection(&area) {
                renderer.fill_quad(quad(check), color::CONTROL_PRESSED);
            }
        }
    }
}

fn draw_brush(renderer: &mut Renderer, mask: &Mask, place: Rectangle, at: Point, clip: Rectangle) {
    let radius = (mask.radius() * place.width.max(place.height)).max(2.0);
    let ring = |radius: f32, color: Color| renderer::Quad {
        bounds: Rectangle::new(
            Point::new(at.x - radius, at.y - radius),
            Size::new(radius * 2.0, radius * 2.0),
        ),
        border: border::rounded(radius).width(1.5).color(color),
        ..Default::default()
    };
    renderer.with_layer(clip, |renderer| {
        renderer.fill_quad(ring(radius + 1.5, Color::BLACK.scale_alpha(0.6)), Color::TRANSPARENT);
        renderer.fill_quad(ring(radius, Color::WHITE), Color::TRANSPARENT);
    });
}

fn draw_divider(renderer: &mut Renderer, x: f32, picture: Rectangle) {
    let bar = |x: f32, y: f32, width: f32, height: f32, radius: f32| renderer::Quad {
        bounds: Rectangle::new(Point::new(x, y), Size::new(width, height)),
        border: border::rounded(radius),
        ..Default::default()
    };
    let line = bar(x - 1.0, picture.y, 2.0, picture.height, 0.0);
    renderer.fill_quad(line, Color::WHITE);
    let middle = picture.center_y();
    let handle = renderer::Quad {
        bounds: Rectangle::new(
            Point::new(x - HANDLE / 2.0, middle - HANDLE / 2.0),
            Size::new(HANDLE, HANDLE),
        ),
        border: border::rounded(HANDLE / 2.0).width(2).color(Color::WHITE),
        ..Default::default()
    };
    renderer.fill_quad(handle, color::WINDOW);
    for offset in [-4.0, 4.0] {
        renderer.fill_quad(bar(x + offset - 1.0, middle - 6.0, 2.0, 12.0, 1.0), color::TEXT);
    }
}

impl<'a, Message: 'a> From<Stage<'a, Message>> for Element<'a, Message> {
    fn from(stage: Stage<'a, Message>) -> Self {
        Self::new(stage)
    }
}
