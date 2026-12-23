//! From an idea to a model in a game engine. The six steps are on the left, the picture or model
//! of the open step is on the stage, and the latest models are below it.

use iced::widget::{column, container, responsive, row};
use iced::{Alignment, Element, Fill};
use lp_core::JobStatus;
use lucide_icons::Icon;

use super::create::{COMPACT_BELOW, Fit};
use super::steps::{self, Header, waiting};
use super::{download, export, line, list_id, tools, upright_line};
use crate::state::create;
use crate::state::studio::asset::Asset;
use crate::state::studio::shape::Shape;
use crate::state::studio::{Blocked, From, Message as Edit, ModelNext, Step};
use crate::state::{List, Message, State};
use crate::theme::space;
use crate::widgets::{Kind, action, gap, icon_button, scroll, subtitle};

mod cutout;
mod picture;
mod ready;
mod shape;
mod skeleton;
mod stage;
mod strip;
pub mod toolbar;

pub fn view(state: &State) -> Element<'_, Message> {
    responsive(|area| {
        let width = if area.width < 1000.0 { 328.0 } else { 348.0 };
        let fit = Fit { compact: area.height < COMPACT_BELOW };
        row![
            container(panel(state, fit)).width(width).height(Fill),
            upright_line(),
            column![stage::view(state), strip::view(state, fit.bottom())]
        ]
        .into()
    })
    .into()
}

/// What the line of the skeleton says as long as there is none.
const OPTIONAL: &str = "Optional, for characters";

fn edit(message: Edit) -> Message {
    Message::Studio(message)
}

fn panel(state: &State, fit: Fit) -> Element<'_, Message> {
    let new = icon_button(
        Kind::Ghost,
        Icon::Plus,
        "Start with another object. This one stays in the library.",
        state.studio_reached(Step::CutOut).then_some(edit(Edit::New)),
    );
    let heading = row![subtitle("3D object"), gap(), new].align_y(Alignment::Center);
    let heading = container(heading).center_y(52).padding([0.0, space::L]);
    let steps = Step::ALL.map(|step| {
        let is_open = state.studio.step == step;
        let content = is_open.then(|| match step {
            Step::Picture => picture::view(state, fit),
            Step::CutOut => cutout::view(state),
            Step::Model => shape::view(state, fit),
            Step::Prepare => ready::view(state, fit),
            Step::Skeleton => skeleton::view(state, fit),
            Step::Export => export::view(state),
        });
        steps::step(header(state, step), content)
    });
    let steps = scroll(column(steps)).id(list_id(List::Steps)).height(Fill);
    column![heading, line(), steps, line(), footer(state, fit)].into()
}

fn name(step: Step) -> &'static str {
    match step {
        Step::Picture => "Picture",
        Step::CutOut => "Cut-out",
        Step::Model => "3D model",
        Step::Prepare => "Ready for games",
        Step::Skeleton => "Skeleton",
        Step::Export => "Export",
    }
}

fn header(state: &State, step: Step) -> Element<'_, Message> {
    steps::header(Header {
        number: step as usize + 1,
        name: name(step),
        summary: summary(state, step),
        is_open: state.studio.step == step,
        reached: state.studio_reached(step),
        done: match step {
            Step::Skeleton => state.studio.rigged.is_some(),
            Step::Export => false,
            _ => state.studio_reached(next(step)),
        },
        working: state.studio_working(step).is_some(),
        open: edit(Edit::Show(step)),
    })
}

fn next(step: Step) -> Step {
    Step::ALL.into_iter().find(|other| *other > step).unwrap_or(step)
}

/// What was chosen in a step, or what it needs before it can start.
fn summary(state: &State, step: Step) -> String {
    let studio = &state.studio;
    if !state.studio_reached(step) {
        let needs = match step {
            Step::Picture => "",
            Step::CutOut => "Needs a picture",
            Step::Model => "Needs a cut-out",
            Step::Prepare => "Needs a 3D model",
            Step::Skeleton => OPTIONAL,
            Step::Export => "Needs step 4",
        };
        return needs.into();
    }
    let of = |id: Option<lp_core::JobId>, first: usize| {
        let asset = id.and_then(|id| state.jobs.get(id)).and_then(Asset::of);
        let facts = asset.map_or(String::new(), |asset| asset.summary());
        facts.split(" · ").skip(first).take(2).collect::<Vec<_>>().join(" · ")
    };
    match step {
        Step::Picture if studio.picture.is_some() => studio.title.clone(),
        Step::Picture if studio.cut_out.is_some() => "Was deleted".into(),
        Step::Picture => String::new(),
        Step::CutOut => match studio.cut_out.as_ref().map(|cut_out| cut_out.seen()) {
            None => String::new(),
            Some(Some(seen)) if seen.empty => "Empty".into(),
            Some(Some(seen)) if seen.cut_off => "Touches the edge".into(),
            Some(_) if studio.cut_out == studio.picture => "Was transparent already".into(),
            Some(_) => "Background removed".into(),
        },
        // There is room for two facts. The name of step 4 says the first one already.
        Step::Model => of(studio.model, 0),
        Step::Prepare => of(studio.ready, 1),
        Step::Skeleton if studio.rigged.is_some() => "Has a skeleton".into(),
        Step::Skeleton => OPTIONAL.into(),
        Step::Export => String::new(),
    }
}

/// The main button of the open step and, if it cannot be pressed, the reason.
fn footer(state: &State, fit: Fit) -> Element<'_, Message> {
    let blocked = state.studio_blocked();
    let (label, symbol) = main_action(state);
    let ready = blocked.is_none() || blocked == Some(Blocked::NoFolder);
    let button = action(Kind::Primary, label, ready.then_some(edit(Edit::Next))).icon(symbol);
    let help: Option<Element<_>> = match &blocked {
        Some(Blocked::Models(workflow)) => {
            Some(download::needed(state, state.templates.models(workflow)))
        }
        Some(Blocked::Form(create::Blocked::ModelMissing(_))) => {
            let needed = state.needed_here();
            Some(download::needed(state, &needed))
        }
        Some(Blocked::Tools) => Some(tools::missing(state)),
        _ if state.studio.step == Step::Export => export::result(state),
        _ => None,
    };
    steps::footer(button, help, hint(state, blocked.as_ref()), fit)
}

fn main_action(state: &State) -> (String, Icon) {
    let studio = &state.studio;
    let onwards = |label: &str| (label.to_owned(), Icon::ArrowRight);
    let problem = studio.picture.as_ref().and_then(|picture| picture.seen()?.problem());
    match studio.step {
        Step::Picture if studio.from == From::Words => {
            let label = match studio.words.images {
                1 => "Make a picture".into(),
                count => format!("Make {count} pictures"),
            };
            (label, Icon::WandSparkles)
        }
        Step::Picture if problem.is_some() => onwards("Use it anyway"),
        Step::Picture => onwards("Use this picture"),
        Step::CutOut => match studio.cut_out.as_ref().map(|cut_out| cut_out.seen()) {
            None => ("Remove the background".into(), Icon::Scissors),
            Some(Some(seen)) if seen.cut_off => onwards("Continue anyway"),
            Some(_) => onwards("Next: 3D model"),
        },
        Step::Model => match state.studio_model_next() {
            ModelNext::Continue => onwards("Next: Ready for games"),
            ModelNext::Show(_) => ("Show this version".into(), Icon::Eye),
            ModelNext::Make => (shape::main_label(state), Icon::Box),
        },
        Step::Prepare => match state.studio_prepare_next() {
            ModelNext::Continue => match studio.after_prepare() {
                Step::Skeleton => onwards("Next: Skeleton"),
                _ => onwards("Next: Export"),
            },
            ModelNext::Show(_) => ("Show this version".into(), Icon::Eye),
            ModelNext::Make => ("Make it ready for games".into(), Icon::PackageCheck),
        },
        Step::Skeleton => match state.studio_skeleton_next() {
            ModelNext::Continue => onwards("Next: Export"),
            ModelNext::Show(_) => ("Show this version".into(), Icon::Eye),
            ModelNext::Make => ("Make the skeleton".into(), Icon::Bone),
        },
        Step::Export if state.export_folder().is_none() => {
            ("Choose a folder".into(), Icon::FolderOpen)
        }
        Step::Export => (format!("Export for {}", state.exports.profile.name()), Icon::Download),
    }
}

fn hint(state: &State, blocked: Option<&Blocked>) -> &'static str {
    let studio = &state.studio;
    match blocked {
        Some(Blocked::Form(create::Blocked::EmptyPrompt)) => "Describe the object to start",
        Some(Blocked::Form(create::Blocked::CheckpointMissing)) => {
            "This checkpoint is not installed any more"
        }
        Some(Blocked::Form(_)) => "Something is missing in the description",
        Some(Blocked::NoPicture) => "Choose a picture to start",
        Some(Blocked::Looking) => "Looking at the picture",
        Some(Blocked::PictureMissing) => "The picture is missing. Choose another one",
        Some(Blocked::TooSmall) => "This picture is too small. Choose another one",
        Some(Blocked::NoCutOut) => "The cut-out was deleted. Begin with a picture",
        Some(Blocked::CutOutMissing) => "The cut-out is missing, so no other version can be made",
        Some(Blocked::NothingLeft) => "Nothing is left of this picture. Choose another one",
        Some(Blocked::Working) if state.studio_job(studio.step).is_some_and(is_waiting) => {
            waiting(state)
        }
        Some(Blocked::Working) => "This is being made right now",
        Some(Blocked::Seed) => "Enter every seed or roll a new one",
        Some(Blocked::NoModel) => "The 3D model it was made from is gone",
        Some(Blocked::Size) => "Enter a size between 0.001 and 1000 metres",
        Some(Blocked::Grid) => "Enter a grid between 0.01 and 100 metres",
        Some(Blocked::Triangles) => "Enter between 48 and 5 000 000 triangles",
        Some(Blocked::NoReady) => "Do step 4 first",
        Some(Blocked::ReadyDamaged) => "The model cannot be opened. Do step 4 again",
        Some(Blocked::Joints) => "Looking for the joints",
        Some(Blocked::Flat) => "Not possible with this model",
        Some(Blocked::NoFolder) => "Where the files for your game should go",
        Some(Blocked::Exporting) => "Exporting takes a few seconds",
        Some(Blocked::Models(_) | Blocked::Tools) => "",
        None => match studio.step {
            Step::Picture if studio.from == From::Words && !state.studio_batch().is_empty() => {
                "Or click a finished picture to go on with it"
            }
            Step::Model => match state.studio_model_next() {
                ModelNext::Continue => "These settings are on the stage already",
                ModelNext::Show(_) => "You have made this version before",
                ModelNext::Make => shape::time(state),
            },
            Step::Prepare => match state.studio_prepare_next() {
                ModelNext::Continue => "These settings are on the stage already",
                ModelNext::Show(_) => "You have made this version before",
                ModelNext::Make => "Takes a few seconds. The original stays as it is.",
            },
            Step::Skeleton => match state.studio_skeleton_next() {
                ModelNext::Continue => "Try the poses first",
                ModelNext::Show(_) => "You have made this version before",
                ModelNext::Make => "Takes a few seconds",
            },
            _ => "Ctrl + Enter",
        },
    }
}

fn is_waiting(job: &lp_core::Job) -> bool {
    job.status == JobStatus::Queued
}

/// A setting with its current value on the right.
fn setting<'a>(
    name: &'a str,
    value: Option<String>,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    super::create::section(name, value, content.into())
}

/// A slider that jumps between fixed values. Other values are shown at the nearest one.
fn steps_slider<'a>(
    values: &'static [u32],
    value: u32,
    set: fn(u32) -> Edit,
) -> Element<'a, Message> {
    let nearest = values
        .iter()
        .enumerate()
        .min_by_key(|(_, known)| known.abs_diff(value))
        .map_or(0, |(index, _)| index as i32);
    let last = values.len() as i32 - 1;
    crate::widgets::slide(0..=last, nearest, 1, move |index| {
        edit(set(values[index.clamp(0, last) as usize]))
    })
    .into()
}

/// The settings that the model on the page was made with.
fn shape_on_page(state: &State) -> Option<Shape> {
    state.studio.model.and_then(|id| state.jobs.get(id)).map(Shape::from_job)
}
