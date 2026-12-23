//! The large picture or model of the open step, and what is known about it.

use std::path::Path;

use iced::widget::{Space, column, container, row, stack};
use iced::{Alignment, Element, Fill};
use lp_core::api::Command;
use lp_core::{Job, JobStatus};
use lp_viewport::{Model, Shading};
use lucide_icons::Icon;

use super::{Edit, edit, picture, skeleton, toolbar};
use crate::format;
use crate::state::create::Message as Words;
use crate::state::images::{Key, Quality, Slot};
use crate::state::made::{Made, What};
use crate::state::studio::asset::Asset;
use crate::state::studio::models::Slot as Loaded;
use crate::state::studio::prepare::Kind as Object;
use crate::state::studio::skeleton::Message as Change;
use crate::state::studio::{From, Input, Look, Step};
use crate::state::{Message, State};
use crate::theme::{self, color, size, space};
use crate::view::create::canvas::{bar_below, centred};
use crate::view::steps::{self, Batch};
use crate::view::{actions, line, zoom_controls};
use crate::widgets::stage::{Content, Stage};
use crate::widgets::{Kind, action, elide, icon, message, spinner};

const EXAMPLES: [(Object, &str, &str); 3] = [
    (Object::Prop, "a lantern", "Old iron lantern with a wooden handle, slightly rusty"),
    (Object::Character, "a knight", "Knight in worn plate armour with a short blue cape"),
    (Object::Piece, "a gate", "Mossy stone wall with an arched wooden gate"),
];

pub fn view(state: &State) -> Element<'_, Message> {
    let studio = &state.studio;
    let content: Element<_> = if let Some(job) = state.studio_failure() {
        problem(job)
    } else {
        match studio.step {
            Step::Picture if studio.from == From::Words => pictures(state),
            Step::Picture => match &studio.picture {
                Some(input) => flat(state, input),
                None => no_picture(),
            },
            Step::CutOut => match studio.cut_out.as_ref().or(studio.picture.as_ref()) {
                Some(input) => flat(state, input),
                None => no_picture(),
            },
            _ => solid(state),
        }
    };
    let content = container(content).width(Fill).height(Fill).style(theme::fill(color::CANVAS));
    let below = below(state).map(|below| column![line(), below]);
    column![content, below].height(Fill).into()
}

fn no_picture<'a>() -> Element<'a, Message> {
    let choose = action(Kind::Secondary, "Choose a file", Some(edit(Edit::PickFile)));
    centred(
        message(
            picture::picture_icon(Icon::ImagePlus),
            "Which object should become a 3D model?",
            "Drop a picture here, or choose one.",
        )
        .push(Space::new().height(space::S))
        .push(choose.icon(Icon::FolderOpen)),
    )
}

// --- Pictures ---

/// All pictures of the description, as large as possible.
fn pictures(state: &State) -> Element<'_, Message> {
    let batch = state.studio_batch();
    if batch.is_empty() {
        let kind = state.studio.kind;
        let examples = EXAMPLES.iter().filter(|(object, ..)| *object == kind);
        let examples = examples.map(|(_, name, prompt)| {
            let fill = edit(Edit::Words(Words::Example(prompt)));
            action(Kind::Secondary, format!("Example: {name}"), Some(fill)).into()
        });
        return centred(
            message(
                picture::picture_icon(picture::symbol(kind)),
                "First, a picture of your object",
                "Describe it on the left. You choose the best picture, and that one becomes the \
                 3D model.",
            )
            .push(Space::new().height(space::S))
            .push(row(examples).spacing(space::S)),
        );
    }
    let done = batch.iter().any(|job| job.status == JobStatus::Succeeded);
    let heading = if done {
        "Click the picture that you like best"
    } else {
        "Your pictures appear here. Then you choose the best one."
    };
    let (width, height) = Made::of(batch[0]).map_or((1, 1), |made| made.size());
    let taken = state.studio.picture.as_ref();
    let taken = taken.and_then(|picture| state.jobs.maker(Path::new(&picture.path)));
    steps::batch(
        state,
        Batch {
            jobs: batch,
            ratio: width as f32 / height as f32,
            taken: taken.map(|maker| maker.id),
            heading,
            help: "Make a 3D model from this picture",
            pick: |id| edit(Edit::Pick(id)),
        },
    )
}

/// One picture. What is transparent in it shows a checkerboard.
fn flat<'a>(state: &'a State, input: &Input) -> Element<'a, Message> {
    let path = state.absolute(&input.path);
    let failed =
        matches!(state.images.get(&Key::File(path.clone(), Quality::Full)), Some(Slot::Failed));
    if failed || input.look == Look::Missing {
        let other = action(
            Kind::Secondary,
            "Choose another picture",
            Some(edit(Edit::Show(Step::Picture))),
        );
        let content = message(
            icon(Icon::ImageOff, 32.0).color(color::TEXT_MUTED).into(),
            "The picture cannot be opened",
            "The file was moved, deleted or damaged outside localpipe.",
        );
        let other = (state.studio.step != Step::Picture).then_some(other);
        return centred(content.push(Space::new().height(space::S)).push(other));
    }
    let picture = state.images.best(&path);
    let size = input.seen().map(|seen| seen.size).or_else(|| picture?.size());
    let (Some(picture), Some(size)) = (picture, size) else {
        return container(spinner(28.0, color::TEXT_SOFT)).center(Fill).into();
    };
    let stage = Stage::new(Content::One(picture), size, state.zoom, Message::Zoom).checkered();
    let stage = container(stage).padding(space::L).width(Fill).height(Fill);
    let zoom = zoom_controls(state.zoom, Message::ZoomStep, Message::ZoomFit);
    let zoom = container(zoom).style(theme::floating);
    stack![stage, container(zoom).align_right(Fill).padding(space::M)].into()
}

// --- Models ---

fn solid(state: &State) -> Element<'_, Message> {
    let studio = &state.studio;
    let Some(path) = state.stage_path() else {
        return match studio.cut_out.as_ref().filter(|cut_out| cut_out.look != Look::Missing) {
            Some(cut_out) => flat(state, cut_out),
            None => centred(message(
                picture::picture_icon(Icon::Box),
                "This model is gone",
                "It was deleted. Click another one below, or begin with a new picture.",
            )),
        };
    };
    if let Some(Loaded::Failed(reason)) = studio.models.get(&path) {
        let again = action(Kind::Secondary, "Try again", Some(edit(Edit::Reload)));
        let content = message(
            icon(Icon::FileX, 32.0).color(color::TEXT_MUTED).into(),
            "This 3D model cannot be shown",
            reason,
        );
        let content = content.push(Space::new().height(space::S));
        let content = centred(content.push(again.icon(Icon::RotateCcw)));
        return column![toolbar::view(state, None), line(), content].into();
    }
    let shown = state.stage_model();
    let content: Element<_> = match shown {
        Some((model, is_current)) => {
            let camera = |camera| edit(Edit::Camera(camera));
            let joints =
                state.stage_joints().filter(|_| is_current && studio.view.shading != Shading::Uv);
            let view = match joints {
                Some(joints) => lp_viewport::viewport_with_joints(
                    model,
                    studio.camera,
                    studio.view,
                    joints,
                    studio.skeleton.chosen,
                    camera,
                    |event| edit(Edit::Skeleton(Change::Joint(event))),
                ),
                None if is_current => {
                    lp_viewport::viewport(model, studio.camera, state.posed_view(), camera)
                }
                None => lp_viewport::viewport(model, studio.camera, studio.view, camera),
            };
            let busy = if !is_current {
                Some(steps::busy("Opening"))
            } else {
                let looks =
                    state.places_joints() && state.stage_joints().is_none() && !state.is_flat();
                looks.then(|| steps::busy("Looking for the joints"))
            };
            stack![view, busy].into()
        }
        None => centred(message(
            spinner(28.0, color::TEXT_SOFT),
            "Opening the 3D model",
            "Large ones take a moment.",
        )),
    };
    let poses = skeleton::poses(state).map(|poses| column![line(), poses]);
    column![toolbar::view(state, shown.map(|(model, _)| model)), line(), content, poses].into()
}

fn problem(job: &Job) -> Element<'_, Message> {
    let what = match Asset::of(job).map(|asset| asset.what) {
        Some(What::CutOut) => "The background could not be removed",
        Some(What::Ready) => "The model could not be made ready",
        Some(What::Rigged) => "The skeleton could not be made",
        _ => "The 3D model could not be made",
    };
    steps::problem(job, what, edit(Edit::Dismiss(job.id)))
}

// --- The line below ---

/// Progress while something is being made, otherwise what is on the stage.
fn below(state: &State) -> Option<Element<'_, Message>> {
    if let Some(job) = state.studio_progress() {
        let cancel = if Made::of(job).is_some() {
            edit(Edit::CancelPictures)
        } else {
            Message::Send(Command::Cancel(job.id))
        };
        return Some(steps::progress(state, job, cancel));
    }
    let studio = &state.studio;
    let job = studio.shown.filter(|_| studio.step >= Step::Model)?;
    let job = state.jobs.get(job)?;
    let model = state.stage_model().filter(|(_, is_current)| *is_current).map(|(model, _)| model);
    let facts = model.map_or_else(|| crate::state::summary(job), |model| facts(state, job, model));
    let text = column![
        elide(state.name_of(job), size::BODY, color::TEXT),
        elide(facts, size::CAPTION, color::TEXT_MUTED),
    ];
    let content = row![text.spacing(space::XS).width(Fill), actions::asset_bar(state, job)];
    Some(bar_below(content.spacing(space::M).align_y(Alignment::Center).into()))
}

/// "Ready · 20 000 triangles · 0.90 × 1.80 × 0.45 m · 2K textures"
fn facts(state: &State, job: &Job, model: &Model) -> String {
    let levels = model.levels();
    let level = &levels[state.studio.view.level.min(levels.len() - 1)];
    let asset = Asset::of(job);
    let mut facts = vec![asset.map_or("", |asset| asset.tag()).to_owned()];
    facts.extend(asset.and_then(|asset| asset.sculptor()).map(|model| model.name().to_owned()));
    facts.push(format!("{} triangles", format::whole(level.triangles as i64)));
    // The engine makes everything about one unit large. Only step 4 gives it a real size.
    if asset.is_some_and(|asset| asset.quality().is_none()) {
        let [width, height, depth] = level.size;
        facts.push(format!("{width:.2} × {height:.2} × {depth:.2} m"));
    }
    match model.texture_size() {
        Some((width, height)) if width == height && width % 1024 == 0 => {
            facts.push(format!("{}K textures", width / 1024));
        }
        Some((width, height)) => facts.push(format!("textures {width} × {height}")),
        None => {}
    }
    facts.join(" · ")
}
