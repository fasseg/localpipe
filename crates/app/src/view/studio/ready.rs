//! Step 4: size, name and everything else a game engine needs.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill};
use lucide_icons::Icon;

use super::{Edit, edit, setting};
use crate::state::studio::ModelNext;
use crate::state::studio::prepare::{
    Axis, Collision, Message as Change, PIECES, Pivot, TILT, TRIANGLES, TURNS,
};
use crate::state::{Message, State};
use crate::theme::{color, space};
use crate::view::create::Fit;
use crate::widgets::{body, caption, field, label, note, segmented, slide};

/// Usual steps in metres, as they are typed.
const GRIDS: [(&str, &str); 4] = [("Off", ""), ("0.5", "0.5"), ("1", "1"), ("2", "2")];

fn change(message: Change) -> Message {
    edit(Edit::Prepare(message))
}

pub fn view(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.studio.prepare;
    let file = form.file_name();
    let differs = file != form.name.trim();
    let name = column![
        label("Name"),
        field("Name of the object", &form.name, |text| change(Change::Name(text))),
        differs.then(|| caption(format!("Files and meshes are called {file}"))),
    ]
    .spacing(space::S);

    let axes = [("Height", Axis::Height), ("Longest side", Axis::Longest)]
        .map(|(name, axis)| (None, name, form.axis == axis, change(Change::Axis(axis))));
    let number = field("Size", &form.size, |text| change(Change::Size(text))).width(76);
    let size = row![number, body("m"), container(segmented(axes, true)).width(Fill)]
        .spacing(space::S)
        .align_y(Alignment::Center);
    // With a grid, the size is shown below that, because it can change it.
    let result = scaled(state).filter(|_| form.grid.is_empty());
    let size = setting("Real size", None, column![size, result.map(caption)].spacing(space::S));

    let degrees = match form.tilt {
        0 => "Off".to_owned(),
        tilt if tilt > 0 => format!("{tilt}° to the front"),
        tilt => format!("{}° to the back", -tilt),
    };
    let tilt = setting(
        "Tilt",
        Some(degrees),
        column![
            slide(-TILT..=TILT, form.tilt, 1, |degrees| change(Change::Tilt(degrees))),
            caption("For models that lean. Look at them from the side to find the right value."),
        ]
        .spacing(space::S),
    );
    let turns = TURNS.map(|turn| {
        let name = match turn {
            0 => "0°",
            90 => "90°",
            180 => "180°",
            _ => "270°",
        };
        (None, name, form.turn == turn, change(Change::Turn(turn)))
    });
    let turn = setting(
        "Turn around",
        None,
        column![
            segmented(turns, true),
            caption(
                "Counter-clockwise, seen from above. Its front should face you \"From the front\"."
            )
        ]
        .spacing(space::S),
    );

    let pivots = [
        ("Bottom", Pivot::Bottom),
        ("Centre", Pivot::Center),
        ("Corner", Pivot::Corner),
        ("As it is", Pivot::Keep),
    ]
    .map(|(name, pivot)| (None, name, form.pivot == pivot, change(Change::Pivot(pivot))));
    let about = match form.pivot {
        Pivot::Bottom => "It stands on the ground where you place it.",
        Pivot::Center => "For things that fly, roll or turn.",
        Pivot::Corner => "The lower left corner at the back. For pieces that are placed on a grid.",
        Pivot::Keep => "The point where the 3D model has it now.",
    };
    let pivot = setting(
        "Pivot: the point it is placed by",
        None,
        column![segmented(pivots, true), caption(about)].spacing(space::S),
    );

    let limit = form.triangle_limit();
    let presets = TRIANGLES.map(|(name, count)| {
        (None, name, limit == Some(count), change(Change::Triangles(count.to_string())))
    });
    let number = field("Number", &form.triangles, |text| change(Change::Triangles(text)));
    let presets = row![container(segmented(presets, true)).width(Fill), number.width(84)];
    let few = form.has_few_triangles().then(|| {
        note(Icon::TriangleAlert, color::TEXT, "Below 1000, most objects lose their shape.")
    });
    let triangles = setting(
        "Triangles at most",
        None,
        column![presets.spacing(space::S).align_y(Alignment::Center), few].spacing(space::S),
    );
    let levels = [("1", 1), ("2", 2), ("3", 3), ("4", 4)]
        .map(|(name, count)| (None, name, form.levels == count, change(Change::Levels(count))));
    let about = if form.levels == 1 {
        "Only the full version. Best for few or large objects."
    } else {
        "Simpler versions for the distance keep the game fast. Each has half the triangles."
    };
    let fewer = fewer_levels(state).map(|count| {
        let text = format!(
            "This model has {count} of them. A simpler one would have ruined its shape, so it was \
             left out."
        );
        note(Icon::Info, color::TEXT_SOFT, text)
    });
    let levels = setting(
        "Levels of detail",
        None,
        column![segmented(levels, true), caption(about), fewer].spacing(space::S),
    );
    column![name, size, grid(state), triangles, levels, collision(state), pivot, tilt, turn]
        .spacing(fit.pick(space::L, space::M))
        .into()
}

/// Stretches the object so that copies of it stand next to each other without gaps.
fn grid(state: &State) -> Element<'_, Message> {
    let form = &state.studio.prepare;
    let presets = GRIDS
        .map(|(name, size)| (None, name, form.grid == size, change(Change::Grid(size.into()))));
    let number = field("Metres", &form.grid, |text| change(Change::Grid(text))).width(76);
    let presets = row![container(segmented(presets, true)).width(Fill), number]
        .spacing(space::S)
        .align_y(Alignment::Center);
    let about = if form.grid.is_empty() {
        "Off. For walls and other pieces that stand next to each other in a row."
    } else {
        "Sides that are close to a whole number of steps are stretched to it. Others stay."
    };
    let result = scaled(state).filter(|_| !form.grid.is_empty() && form.grid().is_some());
    let result = result.map(|text| caption(text).color(color::TEXT_SOFT));
    let content = column![presets, caption(about), result].spacing(space::S);
    setting("Fit to a grid (metres)", None, content)
}

fn collision(state: &State) -> Element<'_, Message> {
    let form = &state.studio.prepare;
    let kinds = [
        ("None", Collision::None),
        ("Box", Collision::Box),
        ("Hull", Collision::Hull),
        ("Pieces", Collision::Pieces),
    ]
    .map(|(name, kind)| (None, name, form.collision == kind, change(Change::Collision(kind))));
    let about = match form.collision {
        Collision::None => {
            "Other things pass through it. Characters usually get theirs in the game."
        }
        Collision::Box => "The simplest and fastest shape.",
        Collision::Hull => "Wraps the object tightly, without hollows or holes.",
        Collision::Pieces => "Several shapes, so that doorways and hollows stay open.",
    };
    let pieces = (form.collision == Collision::Pieces).then(|| {
        let range = *PIECES.start() as i32..=*PIECES.end() as i32;
        let slider = slide(range, form.pieces as i32, 1, |pieces| {
            change(Change::Pieces(pieces.unsigned_abs()))
        });
        setting("Pieces", Some(format!("up to {}", form.pieces)), slider)
    });
    let content = column![segmented(kinds, true), caption(about), pieces].spacing(space::S);
    setting("Collision: what things bump into", None, content)
}

/// The number of levels if the model on the page got fewer than its settings ask for.
fn fewer_levels(state: &State) -> Option<usize> {
    if state.studio_prepare_next() != ModelNext::Continue {
        return None;
    }
    let file = state.model_file(state.studio.ready)?;
    let count = state.studio.models.ready(&state.absolute(file))?.levels().len();
    (count < state.studio.prepare.levels as usize).then_some(count)
}

/// How large it will be in every direction.
fn scaled(state: &State) -> Option<String> {
    let file = state.model_file(state.studio.model)?;
    let model = state.studio.models.ready(&state.absolute(file))?;
    let size = model.levels().first()?.size;
    let [width, height, depth] = state.studio.prepare.scaled(size)?;
    Some(format!("{width:.2} m wide, {height:.2} m high, {depth:.2} m deep"))
}
