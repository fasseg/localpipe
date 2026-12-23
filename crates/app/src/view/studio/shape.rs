//! Step 3: what makes the model, and how good it should be.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill};
use lucide_icons::Icon;

use super::{Edit, edit, setting, shape_on_page, steps_slider};
use crate::format;
use crate::state::studio::prepare::Kind as Object;
use crate::state::studio::shape::{
    FACES, Message as Change, Quality, Sculptor, Seed, Shape, TEXTURES,
};
use crate::state::{Message, State};
use crate::theme::{color, size, space};
use crate::view::create::Fit;
use crate::widgets::focus::Focus;
use crate::widgets::{
    Kind, action, body, caption, disclosure, field, gap, icon, icon_button, label, note, segmented,
    tile, tip_above,
};

fn change(message: Change) -> Message {
    edit(Edit::Shape(message))
}

fn about(quality: Quality) -> &'static str {
    match quality {
        Quality::Draft => "To judge the shape. Colours are still too pale.",
        Quality::Standard => "Full quality, right for most games.",
        Quality::Fine => "Finest detail for close-ups. Large files.",
    }
}

/// What the main button makes, compared with the model on the page.
fn label_of(model: Option<&Shape>, wanted: &Shape) -> &'static str {
    let other = model.filter(|model| model.sculptor != wanted.sculptor);
    match (model.map(|model| model.quality), wanted.quality) {
        (None, Quality::Draft) => "Make a draft",
        (None, _) => "Make the 3D model",
        _ if other.is_some() => match wanted.sculptor {
            Sculptor::Trellis => "Make it with TRELLIS.2",
            Sculptor::Pixal => "Make it with Pixal3D",
        },
        (Some(Quality::Draft), Quality::Standard) => "Make it in full quality",
        (Some(Quality::Draft | Quality::Standard), Quality::Fine) => "Make it in fine quality",
        (Some(_), Quality::Draft) => "Make another draft",
        (Some(_), _) => "Make it with these settings",
    }
}

pub fn main_label(state: &State) -> String {
    if state.studio.model.is_some_and(|id| state.is_damaged(id)) {
        return "Make it again".into();
    }
    label_of(shape_on_page(state).as_ref(), &state.studio.shape).into()
}

/// The choice between the models, with what each is good at for this kind of object.
fn sculptors(state: &State) -> Element<'_, Message> {
    let chosen = state.studio.shape.sculptor;
    let choices = Sculptor::ALL.map(|sculptor| {
        (None, sculptor.name(), sculptor == chosen, change(Change::Sculptor(sculptor)))
    });
    let about = match (chosen, state.studio.kind) {
        (Sculptor::Trellis, _) => {
            "Good for everything, and the better choice for characters and buildings."
        }
        (Sculptor::Pixal, Object::Prop) => {
            "Stays closer to the picture, for example with writing and small parts. Often faster."
        }
        (Sculptor::Pixal, Object::Character) => {
            "Truer colours, but arms can point backwards. TRELLIS.2 is usually better for \
             characters."
        }
        (Sculptor::Pixal, Object::Piece) => {
            "Truer colours, but walls and roofs can get holes. TRELLIS.2 is usually better for \
             buildings."
        }
    };
    let content = column![segmented(choices, true), caption(about)].spacing(space::S);
    setting("Made by", None, content)
}

/// The tiles above the button say how long each quality takes.
pub fn time(state: &State) -> &'static str {
    match state.studio.shape.quality {
        Quality::Draft => "To judge the shape before the long run",
        Quality::Standard | Quality::Fine => "Big solid objects take longest",
    }
}

pub fn view(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.studio.shape;
    let qualities = Quality::ALL.map(|quality| {
        let selected = form.quality == quality;
        let shade = if selected { color::TEXT } else { color::TEXT_SOFT };
        let name =
            row![body(quality.name()).color(shade), gap(), caption(quality.time(form.sculptor))];
        let about = caption(about(quality));
        let content = column![name.align_y(Alignment::Center), about].spacing(2);
        let message = change(Change::Quality(quality));
        let content = container(content).padding([fit.pick(space::S, 6.0), space::M]).width(Fill);
        let tile = tile(content, selected, message.clone()).width(Fill);
        Focus::press(tile, Some(message)).into()
    });
    let qualities = column(qualities).spacing(space::XS + 2.0);

    let has_model = state.studio.model.is_some();
    let others = has_model.then(|| {
        let can = state.studio_working(crate::state::studio::Step::Model).is_none()
            && state.model_source_blocked().is_none();
        let button = |name, symbol, help, message| {
            let message = can.then_some(edit(message));
            let button = action(Kind::Secondary, name, message).icon(symbol).height(32.0).wide();
            tip_above(button, help)
        };
        row![
            container(button(
                "Another shape",
                Icon::Dices,
                "Makes a new version with another shape, in the quality of this one",
                Edit::AnotherShape,
            ))
            .width(Fill),
            container(button(
                "Another texture",
                Icon::Palette,
                "Keeps the shape and paints it anew. Quick while the engine remembers the shape.",
                Edit::AnotherTexture,
            ))
            .width(Fill),
        ]
        .spacing(space::S)
    });

    let faces = format::whole(form.faces.into());
    let triangles = setting(
        "Triangles",
        Some(format!("up to {faces}")),
        steps_slider(&FACES, form.faces, |faces| Edit::Shape(Change::Faces(faces))),
    );
    let textures = TEXTURES.map(|side| {
        let name = match side {
            1024 => "1K",
            2048 => "2K",
            _ => "4K",
        };
        (None, name, form.texture == side, change(Change::Texture(side)))
    });
    let pixels = format!("{0} × {0} pixels", form.texture);
    let texture = setting("Texture size", Some(pixels), segmented(textures, true));
    let quick = has_model.then(|| {
        note(
            Icon::Zap,
            color::TEXT_SOFT,
            "If you change only the triangles or the texture size, it takes seconds as long as \
             the engine still remembers this model.",
        )
    });
    let advanced = disclosure("Advanced", form.advanced, change(Change::ToggleAdvanced));
    let seeds = form.advanced.then(|| seeds(state));
    column![sculptors(state), qualities, others, triangles, texture, quick, advanced, seeds]
        .spacing(fit.pick(space::L, space::M))
        .into()
}

fn seeds(state: &State) -> Element<'_, Message> {
    let rows = Seed::ALL.map(|which| {
        let (name, help) = match which {
            Seed::Structure => ("Rough shape", "Roll a new seed for the rough shape"),
            Seed::Surface => ("Details", "Roll a new seed for the details of the shape"),
            Seed::Texture => ("Texture", "Roll a new seed for the texture"),
        };
        let number = field("Number", state.studio.shape.seed(which), move |text| {
            change(Change::Seed(which, text))
        });
        let roll = Some(change(Change::Roll(which)));
        row![
            container(label(name)).width(88),
            number.padding([6.0, space::M]),
            icon_button(Kind::Secondary, Icon::Dices, help, roll),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center)
        .into()
    });
    let about = caption("The same numbers and settings give the same model again.");
    let symbol = icon(Icon::Sprout, size::ICON).color(color::TEXT_MUTED);
    let heading = row![symbol, label("Seeds")].spacing(space::S).align_y(Alignment::Center);
    column![heading].extend(rows).push(about).spacing(space::S).into()
}
