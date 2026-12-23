//! The viewer with the names of joints written next to them.

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::text::{self, Paragraph as _, Renderer as _, Text};
use iced::advanced::widget::Tree;
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, mouse};
use iced::{
    Border, Color, Element, Event, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, Vector,
    alignment,
};
use lp_core::rig::{Joint, Joints};

use crate::joints;
use crate::widget::State;
use crate::{Camera, Model, Shading, View};

const TEXT: Pixels = Pixels(12.0);
const TEXT_COLOUR: Color = Color::from_rgb8(0xed, 0xed, 0xed);
/// Behind a name: nearly the background of the page, so that the name can be read on any model.
const PLATE: Color = Color::from_rgba8(0x13, 0x13, 0x13, 0.88);
const PLATE_BORDER: Color = Color::from_rgb8(0x4c, 0x4c, 0x4c);
/// Space around a name on its plate, across and upright.
const PADDING: [f32; 2] = [7.0, 3.0];
/// Space between the ring of a joint and its name.
const AWAY: f32 = 7.0;

/// A viewer with joints, and their names on top of it.
pub struct Labelled<'a, Message> {
    /// The shader widget of iced around a [`crate::widget::Viewer`].
    pub viewer: Element<'a, Message>,
    pub model: Model,
    pub camera: Camera,
    pub view: View,
    pub joints: Joints,
    pub chosen: Option<Joint>,
}

impl<Message> Labelled<'_, Message> {
    /// The rings of all joints that are in sight, in logical pixels from the corner of the
    /// viewer, and which of them have their names shown.
    fn rings(&self, state: &State, size: Size) -> (Vec<Rectangle>, Vec<(Joint, Rectangle)>) {
        if self.view.shading == Shading::Uv {
            return (Vec::new(), Vec::new());
        }
        let active = state.active(self.chosen);
        let eye = self.camera.eye(self.model.0.stand(self.view.level).subject, size);
        let places = joints::on_screen(&self.joints, &eye, size);
        let ring = |joint: Joint| {
            let (at, radius) = (places[joint as usize]?, joints::radius(joint, active));
            let corner = Point::new(at.x - radius, at.y - radius);
            Some(Rectangle::new(corner, Size::new(2.0 * radius, 2.0 * radius)))
        };
        let rings = Joint::ALL.into_iter().filter_map(ring).collect();
        let named = active.named().filter_map(|joint| Some((joint, ring(joint)?))).collect();
        (rings, named)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Labelled<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.viewer)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.viewer));
    }

    fn size(&self) -> Size<Length> {
        self.viewer.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.viewer.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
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
        let viewer = self.viewer.as_widget_mut();
        let tree = &mut tree.children[0];
        viewer.update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let viewer = self.viewer.as_widget();
        viewer.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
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
        let tree = &tree.children[0];
        self.viewer.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
        let bounds = layout.bounds();
        let (mut taken, named) = self.rings(tree.state.downcast_ref::<State>(), bounds.size());
        if named.is_empty() {
            return;
        }
        let from_corner = bounds.position() - Point::ORIGIN;
        taken.iter_mut().for_each(|ring| *ring = *ring + from_corner);
        // In a layer of its own, or it would end up below the model.
        renderer.with_layer(bounds, |renderer| {
            for (joint, ring) in named {
                let name = Name::new(renderer, joints::name(joint));
                let plate = beside(ring + from_corner, name.plate, bounds, &taken);
                name.write(renderer, plate, bounds);
                taken.push(plate);
            }
        });
    }
}

/// A name that is ready to be written.
struct Name<'a> {
    text: Text<&'a str>,
    /// The size of the plate behind it.
    plate: Size,
}

impl<'a> Name<'a> {
    fn new(renderer: &Renderer, name: &'a str) -> Self {
        let text = Text {
            content: name,
            bounds: Size::INFINITE,
            size: TEXT,
            line_height: text::LineHeight::default(),
            font: renderer.default_font(),
            align_x: text::Alignment::Left,
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::Basic,
            wrapping: text::Wrapping::None,
        };
        let written = <Renderer as text::Renderer>::Paragraph::with_text(text).min_bounds();
        let plate = Size::new(written.width + 2.0 * PADDING[0], written.height + 2.0 * PADDING[1]);
        // Written into exactly the room it needs: iced cuts text off that has no end.
        Self { text: Text { bounds: written, ..text }, plate }
    }

    fn write(self, renderer: &mut Renderer, plate: Rectangle, within: Rectangle) {
        renderer.fill_quad(
            Quad {
                bounds: plate,
                border: Border { color: PLATE_BORDER, width: 1.0, radius: 4.0.into() },
                ..Quad::default()
            },
            PLATE,
        );
        let corner = plate.position() + Vector::new(PADDING[0], PADDING[1]);
        let text = self.text.with_content(self.text.content.to_owned());
        renderer.fill_text(text, corner, TEXT_COLOUR, within);
    }
}

/// Where the plate of a name goes: to the right of the ring of its joint, or else to the
/// left, above or below it, wherever it stays inside the viewer and hides the least of what
/// is `taken` by other rings and names.
fn beside(ring: Rectangle, plate: Size, within: Rectangle, taken: &[Rectangle]) -> Rectangle {
    let middle = ring.center();
    let (across, upright) = (middle.x - plate.width / 2.0, middle.y - plate.height / 2.0);
    let corners = [
        Point::new(ring.x + ring.width + AWAY, upright),
        Point::new(ring.x - AWAY - plate.width, upright),
        Point::new(across, ring.y - AWAY - plate.height),
        Point::new(across, ring.y + ring.height + AWAY),
    ];
    let places = corners.map(|corner| {
        let plate = Rectangle::new(Point::new(corner.x.round(), corner.y.round()), plate);
        let outside = !plate.is_within(&within);
        let hidden = taken.iter().filter(|taken| **taken != ring && taken.intersects(&plate));
        (plate, (outside, hidden.count()))
    });
    let best = places.iter().min_by_key(|(_, cost)| *cost).unwrap_or(&places[0]);
    best.0
}
