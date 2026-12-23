//! From words or a photo to a material in a game engine, and building pieces that are covered with
//! it. The steps are on the left, as on the 3D page.

use iced::widget::{column, container, responsive, row};
use iced::{Alignment, Element, Fill};
use lp_core::JobStatus;
use lucide_icons::Icon;

use super::create::{COMPACT_BELOW, Fit, section};
use super::steps::{self, Header, waiting};
use super::{download, export, line, list_id, tools, upright_line};
use crate::state::materials::item::Item;
use crate::state::materials::texture::From;
use crate::state::materials::{Blocked, Message as Edit, Step, Tab, kit};
use crate::state::studio::ModelNext;
use crate::state::{List, Message, State};
use crate::theme::space;
use crate::widgets::{Kind, action, icon_button, scroll, segmented};

mod cover;
mod finish;
mod maps;
mod pieces;
mod stage;
mod strip;
mod texture;
mod toolbar;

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

fn edit(message: Edit) -> Message {
    Message::Materials(message)
}

fn panel(state: &State, fit: Fit) -> Element<'_, Message> {
    let page = &state.materials;
    let tabs = [("Material", Tab::Material), ("Building pieces", Tab::Pieces)]
        .map(|(name, tab)| (None, name, page.tab == tab, edit(Edit::Tab(tab))));
    let (help, begun) = match page.tab {
        Tab::Material => (
            "Start another material. This one stays in the library.",
            state.material_reached(Step::Maps) || !state.textures().is_empty(),
        ),
        Tab::Pieces => (
            "Start another set of pieces. This one stays in the library.",
            state.kit_reached(kit::Step::Pieces),
        ),
    };
    let new = icon_button(Kind::Ghost, Icon::Plus, help, begun.then_some(edit(Edit::New)));
    let heading = row![container(segmented(tabs, true)).width(Fill), new]
        .spacing(space::S)
        .align_y(Alignment::Center);
    let heading = container(heading).center_y(52).padding([0.0, space::L]);
    let steps = match page.tab {
        Tab::Material => column(Step::ALL.map(|step| material_step(state, step, fit))),
        Tab::Pieces => column(kit::Step::ALL.map(|step| kit_step(state, step, fit))),
    };
    let steps = scroll(steps).id(list_id(List::MaterialSteps)).height(Fill);
    column![heading, line(), steps, line(), footer(state, fit)].into()
}

// --- The lines on the left ---

fn material_step(state: &State, step: Step, fit: Fit) -> Element<'_, Message> {
    let page = &state.materials;
    let is_open = page.step == step;
    let done = match step {
        Step::Texture => page.texture.is_some(),
        Step::Maps => page.maps.is_some(),
        Step::Finish => page.material.is_some(),
        Step::Export => false,
    };
    let header = steps::header(Header {
        number: step as usize + 1,
        name: match step {
            Step::Texture => "Texture",
            Step::Maps => "Maps",
            Step::Finish => "Finish",
            Step::Export => "Export",
        },
        summary: summary(state, step),
        is_open,
        reached: state.material_reached(step),
        done,
        working: state.material_working(step).is_some(),
        open: edit(Edit::Show(step)),
    });
    let content = is_open.then(|| match step {
        Step::Texture => texture::view(state, fit),
        Step::Maps => maps::view(state),
        Step::Finish => finish::view(state, fit),
        Step::Export => export::view(state),
    });
    steps::step(header, content)
}

fn summary(state: &State, step: Step) -> String {
    let page = &state.materials;
    if !state.material_reached(step) {
        let needs = match step {
            Step::Texture => "",
            Step::Maps => "Needs a texture",
            Step::Finish => "Needs maps",
            Step::Export => "Needs step 3",
        };
        return needs.into();
    }
    let gone = || "Was deleted".to_owned();
    match step {
        Step::Texture if page.texture.is_some() => page.title.clone(),
        Step::Texture if page.maps.is_some() => gone(),
        Step::Texture => String::new(),
        Step::Maps => {
            let maps = page.maps.and_then(|id| state.jobs.get(id)).and_then(Item::of);
            match maps {
                Some(maps) => maps.detail().name().into(),
                None if page.material.is_some() => gone(),
                None => String::new(),
            }
        }
        Step::Finish => {
            let job = page.material.and_then(|id| state.jobs.get(id));
            // The first word is what the step is called anyway.
            let text = job.and_then(Item::of).map(|item| item.summary()).unwrap_or_default();
            text.split_once(" · ").map(|(_, rest)| rest.to_owned()).unwrap_or_default()
        }
        Step::Export => String::new(),
    }
}

fn kit_step(state: &State, step: kit::Step, fit: Fit) -> Element<'_, Message> {
    let page = &state.materials;
    let is_open = page.kit_step == step;
    let title = |id| state.jobs.get(id).map(|job| job.spec.title.clone());
    let summary = match step {
        kit::Step::Cover if page.kit.walls.is_none() && page.built.is_some() => {
            "Was deleted".into()
        }
        kit::Step::Cover => page.kit.walls.and_then(title).unwrap_or_default(),
        kit::Step::Pieces if !state.kit_reached(step) => "Needs a material".into(),
        kit::Step::Pieces => {
            let job = page.built.and_then(|id| state.jobs.get(id));
            let text = job.and_then(Item::of).map(|item| item.summary()).unwrap_or_default();
            text.rsplit_once(" · ").map(|(first, _)| first.to_owned()).unwrap_or_default()
        }
        kit::Step::Export if !state.kit_reached(step) => "Needs step 2".into(),
        kit::Step::Export => String::new(),
    };
    let header = steps::header(Header {
        number: step as usize + 1,
        name: match step {
            kit::Step::Cover => "Materials",
            kit::Step::Pieces => "Pieces",
            kit::Step::Export => "Export",
        },
        summary,
        is_open,
        reached: state.kit_reached(step),
        done: match step {
            kit::Step::Cover => page.kit.walls.is_some(),
            kit::Step::Pieces => page.built.is_some(),
            kit::Step::Export => false,
        },
        working: step == kit::Step::Pieces && state.kit_working().is_some(),
        open: edit(Edit::ShowKit(step)),
    });
    let content = is_open.then(|| match step {
        kit::Step::Cover => cover::view(state),
        kit::Step::Pieces => pieces::view(state, fit),
        kit::Step::Export => export::view(state),
    });
    steps::step(header, content)
}

// --- The main button ---

fn footer(state: &State, fit: Fit) -> Element<'_, Message> {
    let page = &state.materials;
    let blocked = state.materials_blocked();
    let exports = match page.tab {
        Tab::Material => page.step == Step::Export,
        Tab::Pieces => page.kit_step == kit::Step::Export,
    };
    let (label, symbol) = match (exports, page.tab) {
        (true, _) if state.export_folder().is_none() => {
            ("Choose a folder".into(), Icon::FolderOpen)
        }
        (true, _) => (format!("Export for {}", state.exports.profile.name()), Icon::Download),
        (false, Tab::Material) => material_action(state),
        (false, Tab::Pieces) => kit_action(state),
    };
    let help = match blocked {
        Some(Blocked::Models(workflow)) => {
            Some(download::needed(state, state.templates.models(workflow)))
        }
        Some(Blocked::Tools) => Some(tools::missing(state)),
        _ if exports => export::result(state),
        _ => None,
    };
    let ready = blocked.is_none() || blocked == Some(Blocked::NoFolder);
    let button = action(Kind::Primary, label, ready.then_some(edit(Edit::Next))).icon(symbol);
    steps::footer(button, help, hint(state, blocked), fit)
}

fn onwards(label: &str) -> (String, Icon) {
    (label.to_owned(), Icon::ArrowRight)
}

fn made_before() -> (String, Icon) {
    ("Show this version".into(), Icon::Eye)
}

fn material_action(state: &State) -> (String, Icon) {
    let page = &state.materials;
    match page.step {
        Step::Texture => {
            let label = match page.form.images {
                1 => "Make a texture".into(),
                count => format!("Make {count} textures"),
            };
            (label, Icon::WandSparkles)
        }
        Step::Maps => match state.maps_next() {
            ModelNext::Continue => onwards("Next: Finish"),
            ModelNext::Show(_) => made_before(),
            ModelNext::Make => (format!("Make {} maps", page.detail.name()), Icon::Layers),
        },
        Step::Finish => match state.finish_next() {
            ModelNext::Continue => onwards("Next: Export"),
            ModelNext::Show(_) => made_before(),
            ModelNext::Make => ("Save the material".into(), Icon::Save),
        },
        Step::Export => onwards("Export"),
    }
}

fn kit_action(state: &State) -> (String, Icon) {
    match state.materials.kit_step {
        kit::Step::Cover => onwards("Next: Pieces"),
        _ => match state.kit_next() {
            ModelNext::Continue => onwards("Next: Export"),
            ModelNext::Show(_) => made_before(),
            ModelNext::Make => ("Build the pieces".into(), Icon::Blocks),
        },
    }
}

/// Why the main button cannot be pressed, or what to expect from it.
fn hint(state: &State, blocked: Option<Blocked>) -> &'static str {
    let page = &state.materials;
    let Some(blocked) = blocked else { return expect(state) };
    match blocked {
        Blocked::NoWords if page.form.from == From::Photo => "Say what the surface is made of",
        Blocked::NoWords => "Describe the surface to start",
        Blocked::NoPhoto => "Choose a photo to start",
        Blocked::Opening => "Opening the picture",
        Blocked::PhotoMissing => "The picture is missing. Choose another one",
        Blocked::Working => {
            let job = match page.tab {
                Tab::Material => state.material_working(page.step),
                Tab::Pieces => state.kit_working(),
            };
            let waits = job.is_some_and(|job| job.status == JobStatus::Queued);
            if waits { waiting(state) } else { "This is being made right now" }
        }
        Blocked::NoTexture => "The texture was deleted. Begin with another one",
        Blocked::NoMaps => "The maps were deleted, so no other version can be made",
        Blocked::Size => "Enter a size between 0.01 and 100 metres",
        Blocked::NoMaterial => "Do step 3 first",
        Blocked::NoWalls => "Choose a material for the walls",
        Blocked::Damaged => "Files of a material are missing. Choose another one",
        Blocked::Grid => "Enter a grid between 0.5 and 20 metres",
        Blocked::Height => "Enter a height between 1 and 20 metres",
        Blocked::Steep => {
            "Stairs and ramps would be too steep. Use a larger grid or leave them out"
        }
        Blocked::Thickness => "Make the walls thinner: at most half of the grid and the height",
        Blocked::NoPieces => "Choose at least one piece",
        Blocked::NotBuilt => "Do step 2 first",
        Blocked::NoFolder => "Where the files for your game should go",
        Blocked::Exporting => "Exporting takes a few seconds",
        Blocked::Models(_) | Blocked::Tools => "",
    }
}

fn expect(state: &State) -> &'static str {
    let page = &state.materials;
    let next = match (page.tab, page.step, page.kit_step) {
        (Tab::Material, Step::Texture, _) if !state.textures().is_empty() => {
            return "Or click a finished texture to go on with it";
        }
        (Tab::Material, Step::Maps, _) => state.maps_next(),
        (Tab::Material, Step::Finish, _) => state.finish_next(),
        (Tab::Pieces, _, kit::Step::Pieces) => state.kit_next(),
        _ => return "Ctrl + Enter",
    };
    match (next, page.tab, page.step) {
        (ModelNext::Continue, ..) => "These settings are on the stage already",
        (ModelNext::Show(_), ..) => "You have made this version before",
        (ModelNext::Make, Tab::Material, Step::Maps) => page.detail.time(),
        (ModelNext::Make, Tab::Material, _) => "Takes about 2 seconds",
        (ModelNext::Make, Tab::Pieces, _) => "Takes a few seconds",
    }
}

fn setting<'a>(
    name: &'a str,
    value: Option<String>,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    section(name, value, content.into())
}
