//! Details of a cut-out or 3D model.

use std::path::Path;

use iced::widget::{column, container, row, text};
use iced::{Alignment, Element, Fill};
use lp_core::Job;
use lucide_icons::Icon;

use super::{PANEL_WIDTH, fact, origin_facts};
use crate::format;
use crate::state::made::What;
use crate::state::studio::asset::Asset;
use crate::state::studio::prepare::{Collision, Prepare};
use crate::state::studio::shape::{Seed, Shape};
use crate::state::studio::skeleton::Bend;
use crate::state::{Message, State};
use crate::theme::space;
use crate::view::actions;
use crate::widgets::{body, caption, chip, label, scroll};

pub fn view<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    let Some(asset) = Asset::of(job) else { return iced::widget::Space::new().into() };
    let missing = state.output(job).is_none_or(|path| state.images.failed(&path));
    let symbol = if asset.what.is_model() { Icon::Box } else { Icon::Image };
    let height = PANEL_WIDTH - 2.0 * space::L;
    let picture: Element<_> = match state.small_picture(job) {
        Some(picture) => iced::widget::image(&picture.handle)
            .width(Fill)
            .height(height)
            .content_fit(iced::ContentFit::Contain)
            .into(),
        None => container(crate::widgets::cover(None, symbol)).height(height).into(),
    };
    let missing = (missing && !asset.what.is_model())
        .then(|| caption("The file was moved or deleted outside localpipe."));
    let name = column![
        label("Description"),
        body(state.name_of(job)).line_height(1.45).wrapping(text::Wrapping::WordOrGlyph),
    ];
    let mut facts = facts(job, &asset);
    facts.extend(origin_facts(job));
    let facts = column(facts.into_iter().map(|(name, value)| fact(name, value)));
    let content = column![
        picture,
        missing,
        actions::asset_panel(state, job),
        name.spacing(space::XS),
        facts.spacing(space::S),
        origin(state, &asset),
    ];
    scroll(container(content.spacing(space::L)).padding(space::L)).height(Fill).into()
}

fn facts(job: &Job, asset: &Asset<'_>) -> Vec<(&'static str, String)> {
    let triangles = |count: u32| format!("up to {}", format::whole(count.into()));
    match asset.what {
        What::Picture | What::CutOut => vec![("Kind", "Picture without background".into())],
        What::Model => {
            let shape = Shape::from_job(job);
            let seeds = Seed::ALL.map(|which| shape.seed(which).to_owned()).join(", ");
            vec![
                ("Kind", format!("3D model, {}", shape.quality.name().to_lowercase())),
                ("Made by", shape.sculptor.name().into()),
                ("Triangles", triangles(shape.faces)),
                ("Texture", format!("{0} × {0}", shape.texture)),
                ("Seeds", seeds),
            ]
        }
        What::Ready => {
            let form = Prepare::from_job(job);
            let collision = match form.collision {
                Collision::None => "None",
                Collision::Box => "Box",
                Collision::Hull => "Hull",
                Collision::Pieces => "Several pieces",
            };
            vec![
                ("Kind", "3D model, ready for games".into()),
                ("Name", form.file_name()),
                ("Size", form.size_text()),
                ("Triangles", triangles(form.triangle_limit().unwrap_or(0))),
                ("Detail", format!("up to {} levels", form.levels)),
                ("Collision", collision.into()),
            ]
        }
        What::Rigged => {
            let bends = match Bend::of(job) {
                Bend::Stiff => "Stiffly",
                Bend::Normal => "Normally",
                Bend::Soft => "Softly",
            };
            let name = asset.text("name").unwrap_or_default().to_owned();
            vec![
                ("Kind", "3D character with a skeleton".into()),
                ("Name", name),
                ("Bends", bends.into()),
            ]
        }
    }
}

fn origin<'a>(state: &'a State, asset: &Asset<'a>) -> Element<'a, Message> {
    let path = Path::new(asset.input());
    let source: Element<_> = match state.jobs.maker(path) {
        Some(maker) => {
            let name = match asset.what {
                What::Rigged => "Show it without its skeleton",
                What::Ready => "Show the original 3D model",
                What::Model => "Show the cut-out",
                _ => "Show the original picture",
            };
            chip(name, Some(Message::Locate(maker.id)))
        }
        None if path.starts_with("inputs") => caption("An imported picture").into(),
        None => caption("Something that was deleted").into(),
    };
    column![label("Made from"), row![source].align_y(Alignment::Center)].spacing(space::S).into()
}
