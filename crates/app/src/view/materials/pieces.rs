//! Step 2 of the building pieces: their sizes and which ones to build.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill};
use lp_core::JobId;
use lp_core::material::{Piece, STEEPEST, WALKABLE};

use super::{edit, setting};
use crate::state::materials::Message as Edit;
use crate::state::materials::item::Item;
use crate::state::materials::kit::{Kit, Message as Change, Pivot, USUAL_GRIDS, fitted};
use crate::state::{Message, State};
use crate::theme::{color, space};
use crate::view::create::Fit;
use crate::widgets::focus::Focus;
use crate::widgets::{body, caption, chip, drawing, field, gap, label, note, segmented, tile};
use lucide_icons::Icon;

fn change(message: Change) -> Message {
    edit(Edit::Kit(message))
}

fn name(piece: Piece) -> &'static str {
    match piece {
        Piece::Wall => "Wall",
        Piece::HalfWall => "Short wall",
        Piece::Doorway => "Doorway",
        Piece::Archway => "Archway",
        Piece::Window => "Window",
        Piece::Post => "Post",
        Piece::Floor => "Floor",
        Piece::Stairs => "Stairs",
        Piece::Ramp => "Ramp",
    }
}

pub fn view(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.materials.kit;
    let file = form.file_name();
    let title = column![
        label("Name"),
        field("Name of the set", &form.name, |text| change(Change::Name(text))),
        (file != form.name.trim()).then(|| caption(format!("Files and meshes are called {file}"))),
    ]
    .spacing(space::S);

    let grid = form.grid();
    let grids = USUAL_GRIDS.map(|size| {
        let selected = grid.is_some_and(|grid| size.parse() == Ok(grid));
        (None, size, selected, change(Change::Grid(size.into())))
    });
    let number = field("Grid", &form.grid, |text| change(Change::Grid(text))).width(76);
    let grids = row![number, body("m"), container(segmented(grids, true)).width(Fill)]
        .spacing(space::S)
        .align_y(Alignment::Center);
    let adjusted = [(form.walls, "wall"), (form.floors, "floor")];
    let adjusted = adjusted.map(|(material, part)| adjusted_text(state, material, part));
    let adjusted = adjusted.into_iter().flatten();
    let adjusted = adjusted.map(|text| note(Icon::Info, color::TEXT_SOFT, text));
    let about = caption("Every wall and floor is as wide as one step of the grid.");
    let steep = steep_text(form).map(|text| note(Icon::Info, color::TEXT_SOFT, text));
    let grid = column![grids, about].extend(adjusted).extend(steep).spacing(space::S);

    let metres = |name: &'static str, value: &str, set: fn(String) -> Change| {
        let number = field(name, value, move |text| change(set(text)));
        let number = row![number, body("m")].spacing(space::S).align_y(Alignment::Center);
        column![label(name), number].spacing(space::S).width(Fill)
    };
    let sizes = row![
        metres("Storey height", &form.height, Change::Height),
        metres("Wall thickness", &form.thickness, Change::Thickness),
    ]
    .spacing(space::L);

    let pivots = [("Corner", Pivot::Corner), ("Middle", Pivot::Center)]
        .map(|(name, pivot)| (None, name, form.pivot == pivot, change(Change::Pivot(pivot))));
    let about = match form.pivot {
        Pivot::Corner => "Snaps to the lines of the grid. Best for placing pieces by hand.",
        Pivot::Center => "Turns around its middle. Best for tile maps, such as a GridMap.",
    };
    let pivot = setting(
        "Pivot: the point it is placed by",
        None,
        column![segmented(pivots, true), caption(about)].spacing(space::S),
    );
    column![title, pieces(state), setting("Grid", None, grid), sizes, pivot]
        .spacing(fit.pick(space::L, space::M))
        .into()
}

fn pieces(state: &State) -> Element<'_, Message> {
    let chosen = &state.materials.kit.pieces;
    let tiles: Vec<Element<_>> = Piece::ALL
        .into_iter()
        .map(|piece| {
            let on = chosen.contains(&piece);
            let (text, shape) = if on {
                (color::TEXT, color::ACCENT)
            } else {
                (color::TEXT_MUTED, color::TEXT_DISABLED)
            };
            let content = column![drawing(piece, shape), caption(name(piece)).color(text)]
                .spacing(space::XS)
                .align_x(Alignment::Center);
            let message = change(Change::Toggle(piece));
            let tile = tile(container(content).center(Fill), on, message.clone());
            Focus::press(tile.width(Fill).height(60), Some(message)).into()
        })
        .collect();
    let mut tiles = tiles.into_iter();
    let rows = (0..Piece::ALL.len().div_ceil(3))
        .map(|_| row(tiles.by_ref().take(3)).spacing(space::S).into());
    let all = chosen.len() == Piece::ALL.len();
    let (label_all, set) = if all { ("Choose none", false) } else { ("Choose all", true) };
    let header =
        row![label("Pieces"), gap(), chip(label_all, Some(change(Change::AllPieces(set)))),];
    column![header.align_y(Alignment::Center)].extend(rows).spacing(space::S).into()
}

/// Says so if a character could not walk up. Too steep to be built is shown at the button.
fn steep_text(kit: &Kit) -> Option<String> {
    let slope = kit.slope(kit.grid()?).filter(|slope| (WALKABLE..=STEEPEST).contains(slope))?;
    let walkable = |size: &&&str| size.parse().is_ok_and(|grid| kit.slope(grid) <= Some(WALKABLE));
    let better = USUAL_GRIDS.iter().find(walkable);
    let better = better.map_or("A larger grid".into(), |size| format!("A grid of {size} m"));
    Some(format!(
        "The way up rises {slope:.0} degrees. Characters in games usually manage {WALKABLE:.0}. \
         {better} makes it easier to walk."
    ))
}

/// Says so if a texture does not fit the grid in its own size.
fn adjusted_text(state: &State, material: Option<JobId>, part: &str) -> Option<String> {
    let material = Item::of(state.jobs.get(material?)?)?;
    let size = material.number("size")?;
    let new = fitted(size, state.materials.kit.grid()?);
    let short = |metres: f64| crate::format::metres(metres);
    (short(new) != short(size)).then(|| {
        format!(
            "The {part} texture will be {} m instead of {} m wide, so that it fits.",
            short(new),
            short(size)
        )
    })
}
