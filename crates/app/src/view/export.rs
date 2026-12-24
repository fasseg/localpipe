//! The last step of several pages: files for a game engine.

use iced::widget::{column, container, row, text::Wrapping};
use iced::{Alignment, Element, Fill};
use lp_core::{ExportProfile, Movement};
use lucide_icons::Icon;

use super::create::section;
use super::steps::choices;
use crate::state::export::{ExportState, Message as Edit};
use crate::state::materials::item::{Item, Kind as Made};
use crate::state::studio::prepare::{Collision, Prepare};
use crate::state::{Message, Page, State, studio};
use crate::theme::{self, color, size, space};
use crate::widgets::{
    Kind, action, body, caption, chip, field, icon, icon_button, segmented, soft,
};

fn edit(message: Edit) -> Message {
    Message::Export(message)
}

/// What each game engine gets, depending on what is exported.
fn about(state: &State, profile: ExportProfile) -> &'static str {
    if state.exports_character() {
        return character(profile, !state.exports.movements().is_empty());
    }
    let job = state.exportable().and_then(|id| state.jobs.get(id));
    match job.and_then(Item::of).map(|item| item.kind) {
        Some(Made::Pieces) => pieces(profile),
        Some(_) => material(profile),
        None => {
            let form = job.map(Prepare::from_job);
            match form.is_some_and(|form| form.collision == Collision::None) {
                true => without_collision(profile),
                false => model(profile),
            }
        }
    }
}

fn model(profile: ExportProfile) -> &'static str {
    match profile {
        ExportProfile::Godot => {
            "One GLB with collision. Godot makes the levels of detail itself when it imports it."
        }
        ExportProfile::Unity => {
            "An FBX with levels of detail, another one with the collision, and the textures. \
             README.txt explains the few steps in Unity."
        }
        ExportProfile::Unreal => {
            "An FBX with levels of detail and collision, and the textures. README.txt explains the \
             few steps in Unreal."
        }
        ExportProfile::Blender => {
            "One GLB with all levels of detail and the collision. Most other programs open it too."
        }
    }
}

fn without_collision(profile: ExportProfile) -> &'static str {
    match profile {
        ExportProfile::Godot => {
            "One GLB. Godot makes the levels of detail itself when it imports it."
        }
        ExportProfile::Unity => {
            "An FBX with levels of detail, and the textures. README.txt explains the few steps in \
             Unity."
        }
        ExportProfile::Unreal => {
            "An FBX with levels of detail, and the textures. README.txt explains the few steps in \
             Unreal."
        }
        ExportProfile::Blender => {
            "One GLB with all levels of detail. Most other programs open it too."
        }
    }
}

/// Models with a skeleton have no collision. Every game engine brings a capsule for them.
fn character(profile: ExportProfile, moves: bool) -> &'static str {
    match (profile, moves) {
        (ExportProfile::Godot, true) => {
            "One GLB with the skeleton and the movements. Godot makes the levels of detail itself. \
             README.txt explains how to play them."
        }
        (ExportProfile::Godot, false) => {
            "One GLB with the skeleton. Godot makes the levels of detail itself. README.txt \
             explains how to use animations with it."
        }
        (ExportProfile::Unity, true) => {
            "An FBX with the skeleton, the movements and levels of detail, and the textures. \
             README.txt explains the few steps in Unity."
        }
        (ExportProfile::Unity, false) => {
            "An FBX with the skeleton and levels of detail, and the textures. README.txt explains \
             the few steps in Unity."
        }
        (ExportProfile::Unreal, true) => {
            "An FBX with the skeleton and levels of detail, one more for every movement, and the \
             textures. README.txt explains the few steps in Unreal."
        }
        (ExportProfile::Unreal, false) => {
            "An FBX with the skeleton and levels of detail, and the textures. README.txt explains \
             the few steps in Unreal."
        }
        (ExportProfile::Blender, true) => {
            "One GLB with the skeleton, the movements and all levels of detail. Most other \
             programs open it too."
        }
        (ExportProfile::Blender, false) => {
            "One GLB with the skeleton and all levels of detail. Most other programs open it too."
        }
    }
}

fn material(profile: ExportProfile) -> &'static str {
    match profile {
        ExportProfile::Godot => {
            "Two materials to drag onto objects: one for level blocks that always has the real \
             size, and one for models."
        }
        ExportProfile::Unity | ExportProfile::Unreal => {
            "The pictures in the form that it expects. README.txt explains the few steps to a \
             material."
        }
        ExportProfile::Blender => "A .blend file with the material for your asset library.",
    }
}

fn pieces(profile: ExportProfile) -> &'static str {
    match profile {
        ExportProfile::Godot => {
            "One GLB with collision. README.txt explains how to snap the pieces to the grid."
        }
        ExportProfile::Unity | ExportProfile::Unreal => {
            "An FBX for each piece, the collision and the textures. README.txt explains the few \
             steps."
        }
        ExportProfile::Blender => "One GLB with all pieces. Most other programs open it too.",
    }
}

/// Offered if there is a version with a skeleton and one without.
fn skeleton(state: &State) -> Option<Element<'_, Message>> {
    let studio = &state.studio;
    if state.page != Page::Studio || studio.rigged.is_none() || studio.ready.is_none() {
        return None;
    }
    let choice = [("With skeleton", true), ("Without", false)].map(|(name, with)| {
        let message = Message::Studio(studio::Message::WithSkeleton(with));
        (None, name, studio.with_skeleton == with, message)
    });
    Some(section("Skeleton", None, segmented(choice, true)))
}

/// What the character can do in the game. The movements are chosen while they play on the stage.
fn movements(state: &State) -> Option<Element<'_, Message>> {
    if !state.exports_character() {
        return None;
    }
    let chosen = state.exports.movements();
    let count = Movement::all().len();
    let chips = chosen
        .iter()
        .map(|movement| chip(movement.name.as_str(), Some(edit(Edit::Movement(movement, false)))));
    let chips = row(chips).spacing(space::XS).wrap().vertical_spacing(space::XS);
    let help = if chosen.is_empty() {
        "None. Play one below the character to add it."
    } else {
        "Click one to take it out. Play others below the character to add them."
    };
    let button = |name, all: bool, is_there: bool| {
        let message = (!is_there).then_some(edit(Edit::Movements(all)));
        action(Kind::Secondary, name, message).height(32.0).wide()
    };
    let buttons =
        row![button("All", true, chosen.len() == count), button("None", false, chosen.is_empty())];
    let content =
        column![(!chosen.is_empty()).then_some(chips), caption(help), buttons.spacing(space::S)];
    let value = Some(format!("{} of {count}", chosen.len()));
    Some(section("Movements", value, content.spacing(space::S)))
}

pub fn view(state: &State) -> Element<'_, Message> {
    let exports = &state.exports;
    let engines = ExportProfile::ALL
        .map(|profile| (profile.name(), exports.profile == profile, edit(Edit::Profile(profile))));
    let engines = column![choices(engines, 2, 40.0), caption(about(state, exports.profile))];

    let choose = icon_button(
        Kind::Secondary,
        Icon::FolderOpen,
        "Choose a folder",
        Some(edit(Edit::PickFolder)),
    );
    let path = field("Folder of your game", &exports.folder, |text| edit(Edit::Folder(text)));
    let folder = row![path.on_submit(Message::Generate), choose].spacing(space::S);
    let wrong = !exports.folder.trim().is_empty() && state.export_folder().is_none();
    let help = if wrong {
        "Enter the full path, which starts with /"
    } else {
        "Every export gets a folder of its own in there."
    };
    let folder = column![folder.align_y(Alignment::Center), caption(help)].spacing(space::S);
    column![
        skeleton(state),
        movements(state),
        section("Where do you want to use it?", None, engines.spacing(space::S)),
        section("Folder", None, folder)
    ]
    .spacing(space::L)
    .into()
}

/// Stands above the main button, where it is seen in a small window too.
pub fn result(state: &State) -> Option<Element<'_, Message>> {
    let result: Element<_> = match state.export_state()? {
        // The line below the button says so.
        ExportState::Working => return None,
        ExportState::Failed(problem) => {
            let symbol = container(icon(Icon::CircleAlert, size::ICON).color(color::DANGER));
            let content = row![
                symbol.padding([1.0, 0.0]),
                soft(problem).width(Fill).wrapping(Wrapping::WordOrGlyph)
            ];
            container(content.spacing(space::S))
                .padding(space::M)
                .width(Fill)
                .style(theme::alert)
                .into()
        }
        ExportState::Done { folder, files } => {
            let mark = icon(Icon::Check, size::ICON).color(color::ACCENT);
            let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy();
            let count = match files.len() {
                1 => "1 file".to_owned(),
                count => format!("{count} files"),
            };
            // Names have no spaces to break a line at.
            let place = body(format!("{count} in {name}")).wrapping(Wrapping::WordOrGlyph);
            let heading =
                row![mark, place.width(Fill)].spacing(space::S).align_y(Alignment::Center);
            let open = Some(Message::OpenFolder(folder.clone()));
            let open = action(Kind::Secondary, "Open folder", open).icon(Icon::FolderOpen);
            let content = column![heading, open.wide().height(32.0)].spacing(space::M);
            container(content).padding(space::M).width(Fill).style(theme::hint).into()
        }
    };
    Some(result)
}
