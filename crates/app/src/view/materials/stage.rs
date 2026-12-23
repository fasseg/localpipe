//! The large picture or model of the open step, and what is known about it.

use iced::widget::{Space, column, container, row, stack};
use iced::{Alignment, Element, Fill};
use lp_core::Job;
use lp_core::api::Command;
use lucide_icons::Icon;

use super::{edit, toolbar};
use crate::state::images::Slot;
use crate::state::materials::item::{Item, Kind as Made};
use crate::state::materials::texture::{From, Kind as Surface, Message as Words};
use crate::state::materials::{Message as Edit, Step, Tab, kit};
use crate::state::{Message, State};
use crate::theme::{self, color, size, space};
use crate::view::create::canvas::{bar_below, centred};
use crate::view::steps::{self, Batch};
use crate::view::{actions, line, zoom_controls};
use crate::widgets::stage::{Content, Stage};
use crate::widgets::{Kind, action, elide, icon, message, spinner};

/// One for each kind of surface.
fn example(kind: Surface) -> (&'static str, &'static str) {
    match kind {
        Surface::Ground => ("cobblestones", "Old grey cobblestones with a little moss in the gaps"),
        Surface::Wall => ("bricks", "Old red bricks with light mortar"),
        Surface::Wood => ("floor boards", "Weathered oak floor boards with small gaps"),
        Surface::Metal => ("rusty steel", "Bare steel plates with rivets and patches of rust"),
        Surface::Fabric => ("linen", "Coarse grey linen with visible threads"),
        Surface::Rock => ("granite", "Rough grey granite with fine cracks"),
    }
}

pub fn view(state: &State) -> Element<'_, Message> {
    let page = &state.materials;
    let content = if let Some(job) = state.material_failure() {
        problem(job)
    } else if page.tab == Tab::Material && page.step == Step::Texture {
        textures(state)
    } else if state.stage_picture().is_some() {
        flat(state)
    } else {
        solid(state)
    };
    let content = container(content).width(Fill).height(Fill).style(theme::fill(color::CANVAS));
    let below = below(state).map(|below| column![line(), below]);
    column![content, below].height(Fill).into()
}

fn big_icon<'a>(symbol: Icon) -> Element<'a, Message> {
    icon(symbol, 36.0).color(color::TEXT_MUTED).into()
}

fn textures(state: &State) -> Element<'_, Message> {
    let form = &state.materials.form;
    let batch = state.textures();
    if batch.is_empty() {
        return match (form.from, &form.photo) {
            (From::Photo, Some(photo)) => {
                let path = state.absolute(&photo.path);
                let failed = state.images.failed(&path);
                match state.images.best(&path) {
                    Some(picture) => {
                        let size = picture.size().unwrap_or((1, 1));
                        let stage =
                            Stage::new(Content::One(picture), size, state.zoom, Message::Zoom);
                        zoomable(state, stage)
                    }
                    None if failed => missing(),
                    None => container(spinner(28.0, color::TEXT_SOFT)).center(Fill).into(),
                }
            }
            (From::Photo, None) => {
                let choose = action(Kind::Secondary, "Choose a file", Some(edit(Edit::PickFile)));
                centred(
                    message(
                        big_icon(Icon::ImagePlus),
                        "Which surface should become a material?",
                        "Drop a photo of it here, or choose one.",
                    )
                    .push(Space::new().height(space::S))
                    .push(choose.icon(Icon::FolderOpen)),
                )
            }
            (From::Words, _) => {
                let (name, words) = example(form.kind);
                let fill = Some(edit(Edit::Texture(Words::Example(words))));
                centred(
                    message(
                        big_icon(Icon::SwatchBook),
                        "First, a texture",
                        "Describe a surface on the left. You choose the best picture. Its edges \
                         fit together, so it can cover any area.",
                    )
                    .push(Space::new().height(space::S))
                    .push(action(
                        Kind::Secondary,
                        format!("Example: {name}"),
                        fill,
                    )),
                )
            }
        };
    }
    let done = batch.iter().any(|job| crate::state::made::is_kept(job));
    steps::batch(
        state,
        Batch {
            jobs: batch,
            ratio: 1.0,
            taken: state.materials.texture,
            heading: if done {
                "Click the texture that you like best"
            } else {
                "Your textures appear here. Then you choose the best one."
            },
            help: "Make a material from this texture",
            pick: |id| edit(Edit::Pick(id)),
        },
    )
}

fn missing<'a>() -> Element<'a, Message> {
    centred(message(
        icon(Icon::ImageOff, 32.0).color(color::TEXT_MUTED).into(),
        "The picture cannot be opened",
        "The file was moved, deleted or damaged outside localpipe.",
    ))
}

fn zoomable<'a>(state: &'a State, stage: Stage<'a, Message>) -> Element<'a, Message> {
    let stage = container(stage).padding(space::L).width(Fill).height(Fill);
    let zoom = zoom_controls(state.zoom, Message::ZoomStep, Message::ZoomFit);
    let zoom = container(zoom).style(theme::floating);
    stack![stage, container(zoom).align_right(Fill).padding(space::M)].into()
}

/// The texture or one of the maps, several times next to each other.
fn flat(state: &State) -> Element<'_, Message> {
    let slot = state.stage_key().and_then(|key| state.images.get(&key));
    let content = match slot {
        Some(Slot::Ready(picture)) => {
            let size = picture.size().unwrap_or((1, 1));
            zoomable(state, Stage::new(Content::One(picture), size, state.zoom, Message::Zoom))
        }
        Some(Slot::Failed) => missing(),
        _ => container(spinner(28.0, color::TEXT_SOFT)).center(Fill).into(),
    };
    column![toolbar::view(state, None), line(), content].into()
}

fn solid(state: &State) -> Element<'_, Message> {
    let page = &state.materials;
    if state.stage_solid().is_none() {
        return nothing(state);
    }
    if let Some(reason) = state.stage_problem() {
        let again = action(Kind::Secondary, "Try again", Some(edit(Edit::Reload)));
        let heading = match page.tab {
            Tab::Material => "This material cannot be shown",
            Tab::Pieces => "This cannot be shown",
        };
        let symbol = icon(Icon::FileX, 32.0).color(color::TEXT_MUTED).into();
        let content = message(symbol, heading, reason).push(Space::new().height(space::S));
        let content = centred(content.push(again.icon(Icon::RotateCcw)));
        return column![toolbar::view(state, None), line(), content].into();
    }
    let shown = state.stage_surface();
    let content: Element<_> = match shown {
        Some((model, is_current)) => {
            let camera = |camera| edit(Edit::Camera(camera));
            let view = state.stage_view();
            let view = lp_viewport::viewport(model, page.seen().camera, view, camera);
            stack![view, (!is_current).then(|| steps::busy("Opening"))].into()
        }
        None => centred(message(
            spinner(28.0, color::TEXT_SOFT),
            "Opening it in 3D",
            "Large textures take a moment.",
        )),
    };
    column![toolbar::view(state, shown.map(|(model, _)| model)), line(), content].into()
}

fn nothing(state: &State) -> Element<'_, Message> {
    let page = &state.materials;
    centred(match page.tab {
        Tab::Material => message(
            big_icon(Icon::SwatchBook),
            "This material is gone",
            "It was deleted. Click another one below, or begin with a new texture.",
        ),
        Tab::Pieces if page.kit_step != kit::Step::Cover => message(
            big_icon(Icon::BrickWall),
            "The material was deleted",
            "Choose another one in step 1.",
        ),
        Tab::Pieces if state.has_materials() => message(
            big_icon(Icon::BrickWall),
            "What are your walls made of?",
            "Choose a material on the left. Then you get walls, floors, stairs and more that fit \
             together on a grid.",
        ),
        Tab::Pieces => message(
            big_icon(Icon::BrickWall),
            "First you need a material",
            "Building pieces are walls, floors and stairs that fit together on a grid. They are \
             covered with a material that you made here.",
        )
        .push(Space::new().height(space::S))
        .push(
            action(Kind::Secondary, "Make a material", Some(edit(Edit::Tab(Tab::Material))))
                .icon(Icon::SwatchBook),
        ),
    })
}

fn problem(job: &Job) -> Element<'_, Message> {
    let what = match Item::of(job).map(|item| item.kind) {
        Some(Made::Maps) => "The maps could not be made",
        Some(Made::Pieces) => "The pieces could not be built",
        _ => "The material could not be saved",
    };
    steps::problem(job, what, edit(Edit::Dismiss(job.id)))
}

// --- The line below ---

/// Progress while something is being made, otherwise what is on the stage.
fn below(state: &State) -> Option<Element<'_, Message>> {
    let page = &state.materials;
    if let Some(job) = state.material_progress() {
        let is_texture = Item::of(job).is_some_and(|item| item.kind == Made::Texture);
        let cancel = if is_texture {
            edit(Edit::CancelTextures)
        } else {
            Message::Send(Command::Cancel(job.id))
        };
        return Some(steps::progress(state, job, cancel));
    }
    let of = |id: Option<lp_core::JobId>| id.and_then(|id| state.jobs.get(id));
    let job = match (page.tab, page.step) {
        (Tab::Material, Step::Texture) => None,
        (Tab::Material, Step::Export) => of(page.material),
        // What is saved is only on the stage if nothing was changed since.
        (Tab::Material, _) => {
            let saved = state.finish_next() == crate::state::studio::ModelNext::Continue;
            of(page.material.filter(|_| saved)).or(of(page.maps)).or(of(page.texture))
        }
        (Tab::Pieces, _) if page.kit_step == kit::Step::Cover => of(page.kit.walls),
        (Tab::Pieces, _) => of(page.built),
    }?;
    let text = column![
        elide(state.name_of(job), size::BODY, color::TEXT),
        elide(crate::state::summary(job), size::CAPTION, color::TEXT_MUTED),
    ];
    let content = row![text.spacing(space::XS).width(Fill), actions::asset_bar(state, job)];
    Some(bar_below(content.spacing(space::M).align_y(Alignment::Center).into()))
}
