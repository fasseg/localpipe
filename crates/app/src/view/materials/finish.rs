//! Step 3: what no picture can tell, such as the real size. Everything is seen on the stage at
//! once.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill};
use lp_core::material::Metal;

use super::{edit, setting};
use crate::state::materials::Message as Edit;
use crate::state::materials::finish::{GLOSS, Message as Change, RELIEF, USUAL_SIZES};
use crate::state::materials::texture::Kind;
use crate::state::{Message, State};
use crate::theme::space;
use crate::view::create::Fit;
use crate::widgets::{body, caption, field, gap, label, segmented, slide};

fn change(message: Change) -> Message {
    edit(Edit::Finish(message))
}

/// Something of a known size to compare the texture with.
fn compare(kind: Kind) -> &'static str {
    match kind {
        Kind::Ground => "A paving stone is about 10 cm wide, a leaf about 6 cm.",
        Kind::Wall => "A brick is about 21 cm wide.",
        Kind::Wood => "A floor board is about 15 cm wide.",
        Kind::Metal => "The head of a rivet is about 2 cm wide.",
        Kind::Fabric => "A thread of coarse linen is about 1 mm wide.",
        Kind::Rock => "A hand is about 10 cm wide.",
    }
}

pub fn view(state: &State, fit: Fit) -> Element<'_, Message> {
    let page = &state.materials;
    let form = &page.finish;
    let file = form.file_name();
    let name = column![
        label("Name"),
        field("Name of the material", &form.name, |text| change(Change::Name(text))),
        (file != form.name.trim()).then(|| caption(format!("Files are called {file}"))),
    ]
    .spacing(space::S);

    let metres = form.metres();
    let sizes = USUAL_SIZES.map(|size| {
        let selected = metres.is_some_and(|metres| size.parse() == Ok(metres));
        (None, size, selected, change(Change::UsualSize(size)))
    });
    let number = field("Size", &form.size, |text| change(Change::Size(text)))
        .on_submit(change(Change::ShowSize))
        .width(76);
    let size = row![number, body("m"), container(segmented(sizes, true)).width(Fill)]
        .spacing(space::S)
        .align_y(Alignment::Center);
    let waits = metres.is_some_and(|metres| metres != form.shown);
    let help = if waits {
        "Press Enter to see this size on the stage.".to_owned()
    } else {
        format!("How much of the surface one texture covers. {}", compare(page.kind()))
    };
    let size = setting("Real width", None, column![size, caption(help)].spacing(space::S));

    let relief = slider("Relief", form.relief, RELIEF, ("Flat", "Deep"), Change::Relief);
    let gloss = slider("Gloss", form.gloss, GLOSS, ("Dull", "Shiny"), Change::Gloss);

    let metals = [("None", Metal::None), ("All", Metal::All), ("Grey parts", Metal::GreyParts)]
        .map(|(name, metal)| (None, name, form.metal == metal, change(Change::Metal(metal))));
    let about = match form.metal {
        Metal::None => "Stone, wood, fabric, and metal under paint.",
        Metal::All => "Bare metal everywhere.",
        Metal::GreyParts => "Grey is bare metal, colourful parts are rust or paint.",
    };
    let metal =
        setting("Metal", None, column![segmented(metals, true), caption(about)].spacing(space::S));
    column![name, size, relief, gloss, metal].spacing(fit.pick(space::L, space::M)).into()
}

fn slider<'a>(
    name: &'a str,
    value: i32,
    range: std::ops::RangeInclusive<i32>,
    ends: (&'a str, &'a str),
    set: fn(i32) -> Change,
) -> Element<'a, Message> {
    let signed = *range.start() < 0;
    let text = match value {
        0 if signed => "As measured".into(),
        value if signed => format!("{value:+} %"),
        value => format!("{value} %"),
    };
    let slider = slide(range, value, 5, move |value| change(set(value)));
    let ends = row![caption(ends.0), gap(), caption(ends.1)];
    setting(name, Some(text), column![slider, ends].spacing(space::XS))
}
