//! What is known about a texture, material or set of building pieces.

use std::path::Path;

use iced::widget::{column, container, row, text};
use iced::{Alignment, Element, Fill};
use lp_core::Job;

use super::{PANEL_WIDTH, fact, origin_facts};
use crate::state::materials::finish::Finish;
use crate::state::materials::item::{Item, Kind};
use crate::state::materials::kit::{Kit, Part, Pivot};
use crate::state::materials::texture::Kind as Surface;
use crate::state::{Message, State};
use crate::theme::space;
use crate::view::{actions, symbol};
use crate::widgets::{body, caption, chip, cover, label, scroll};

pub fn view<'a>(state: &'a State, job: &'a Job, item: Item<'a>) -> Element<'a, Message> {
    let height = PANEL_WIDTH - 2.0 * space::L;
    let picture: Element<_> = match state.small_picture(job) {
        Some(picture) => iced::widget::image(&picture.handle)
            .width(Fill)
            .height(height)
            .content_fit(iced::ContentFit::Contain)
            .into(),
        None => container(cover(None, symbol(job))).height(height).into(),
    };
    let missing = item.kind == Kind::Texture
        && state.output(job).is_none_or(|path| state.images.failed(&path));
    let missing = missing.then(|| caption("The file was moved or deleted outside localpipe."));
    let name = column![
        label("Description"),
        body(state.name_of(job)).line_height(1.45).wrapping(text::Wrapping::WordOrGlyph),
    ];
    let mut facts = facts(job, &item);
    if job.outputs.len() > 1 {
        facts.push(("Files", job.outputs.len().to_string()));
    }
    facts.extend(origin_facts(job));
    let facts = column(facts.into_iter().map(|(name, value)| fact(name, value)));
    let content = column![
        picture,
        missing,
        actions::asset_panel(state, job),
        name.spacing(space::XS),
        facts.spacing(space::S),
        origin(state, &item),
    ];
    scroll(container(content.spacing(space::L)).padding(space::L)).height(Fill).into()
}

fn facts(job: &Job, item: &Item<'_>) -> Vec<(&'static str, String)> {
    let repeats = if item.is_sideways() { "Only sideways" } else { "In all directions" };
    match item.kind {
        Kind::Texture => vec![
            ("Kind", format!("Texture, {}", Surface::of_job(job).name().to_lowercase())),
            ("Repeats", repeats.into()),
        ],
        Kind::Maps => vec![
            ("Kind", format!("Maps of a texture, {}", item.detail().name())),
            ("Repeats", repeats.into()),
        ],
        Kind::Material => {
            let form = Finish::from_job(job);
            let metal = form.metal_text();
            let metal = metal[..1].to_uppercase() + &metal[1..];
            vec![
                ("Kind", "Material".into()),
                ("Name", item.text("name").unwrap_or_default().to_owned()),
                ("Real width", format!("{} m", form.size)),
                ("Relief", format!("{} %", form.relief)),
                ("Metal", metal),
            ]
        }
        Kind::Pieces => {
            let form = Kit::from_job(job);
            let pivot = match form.pivot {
                Pivot::Corner => "Corner",
                Pivot::Center => "Middle",
            };
            vec![
                ("Kind", format!("Building pieces, {}", form.pieces.len())),
                ("Name", item.text("name").unwrap_or_default().to_owned()),
                ("Grid", format!("{} m", form.grid)),
                ("Height", format!("{} m", form.height)),
                ("Thickness", format!("{} m", form.thickness)),
                ("Pivot", pivot.into()),
            ]
        }
    }
}

fn origin<'a>(state: &'a State, item: &Item<'a>) -> Option<Element<'a, Message>> {
    let source = |path: &'a str, name: &'static str| -> Element<'a, Message> {
        let path = Path::new(path);
        match state.jobs.maker(path) {
            Some(maker) => chip(name, Some(Message::Locate(maker.id))),
            None if path.starts_with("inputs") => caption("An imported picture").into(),
            None => caption("Something that was deleted").into(),
        }
    };
    let input = item.input()?;
    let sources = match item.kind {
        Kind::Texture => row![source(input, "Show the original picture")],
        Kind::Maps => row![source(input, "Show the texture")],
        Kind::Material => row![source(input, "Show the maps")],
        Kind::Pieces => {
            let floors =
                Part::Floors.material(item.job).map(|file| source(file, "Show the floors"));
            row![source(input, "Show the walls"), floors]
        }
    };
    let sources = sources.spacing(space::S).align_y(Alignment::Center);
    Some(column![label("Made from"), sources].spacing(space::S).into())
}
