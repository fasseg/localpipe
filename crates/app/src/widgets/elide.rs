//! One line of text that ends in "…" when it does not fit. iced 0.14 can only wrap or clip.

use iced::advanced::text::{self, Paragraph as _, Renderer as _};
use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::widget::{Operation, text::Style};
use iced::advanced::{Layout, Widget, layout, mouse, renderer};
use iced::{Color, Element, Length, Rectangle, Renderer, Size, Theme, alignment};

type Paragraph = <Renderer as text::Renderer>::Paragraph;

pub struct Elide<'a> {
    content: text::Fragment<'a>,
    size: f32,
    color: Color,
}

pub fn elide<'a>(content: impl text::IntoFragment<'a>, size: f32, color: Color) -> Elide<'a> {
    let mut content = content.into_fragment();
    if content.contains('\n') {
        content = content.split_whitespace().collect::<Vec<_>>().join(" ").into();
    }
    Elide { content, size, color }
}

#[derive(Default)]
struct State {
    /// What was measured last: content, width, size.
    key: Option<(String, f32, f32)>,
    paragraph: Paragraph,
}

impl Elide<'_> {
    fn paragraph(&self, content: &str, renderer: &Renderer) -> Paragraph {
        Paragraph::with_text(text::Text {
            content,
            bounds: Size::INFINITE,
            size: self.size.into(),
            line_height: text::LineHeight::default(),
            font: renderer.default_font(),
            align_x: text::Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        })
    }

    fn fit(&self, width: f32, renderer: &Renderer) -> Paragraph {
        let full = self.paragraph(&self.content, renderer);
        if full.min_width() <= width {
            return full;
        }
        let ends: Vec<usize> = self.content.char_indices().map(|(at, _)| at).collect();
        let shortened = |chars: usize| {
            let text =
                format!("{}…", self.content[..ends[chars]].trim_end_matches([' ', ',', '·']));
            self.paragraph(&text, renderer)
        };
        let (mut fits, mut too_long) = (0, ends.len());
        while too_long - fits > 1 {
            let middle = (fits + too_long) / 2;
            if shortened(middle).min_width() <= width { fits = middle } else { too_long = middle }
        }
        shortened(fits)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Elide<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let width = limits.max().width;
        let current = state.key.as_ref().is_some_and(|(content, w, size)| {
            *content == self.content && *w == width && *size == self.size
        });
        if !current {
            state.paragraph = self.fit(width, renderer);
            state.key = Some((self.content.to_string(), width, self.size));
        }
        layout::Node::new(limits.resolve(
            Length::Shrink,
            Length::Shrink,
            state.paragraph.min_bounds(),
        ))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let appearance = Style { color: Some(self.color) };
        iced::advanced::widget::text::draw(
            renderer,
            style,
            layout.bounds(),
            &state.paragraph,
            appearance,
            viewport,
        );
    }

    fn operate(
        &mut self,
        _tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.text(None, layout.bounds(), &self.content);
    }
}

impl<'a, Message: 'a> From<Elide<'a>> for Element<'a, Message> {
    fn from(elide: Elide<'a>) -> Self {
        Self::new(elide)
    }
}
