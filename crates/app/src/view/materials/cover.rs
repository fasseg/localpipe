//! Step 1 of the building pieces: which materials they are covered with.

use iced::widget::{column, container, row};
use iced::{Element, Fill};
use lp_core::{Job, JobId};
use lucide_icons::Icon;

use super::{edit, setting};
use crate::state::materials::kit::Part;
use crate::state::materials::{Message as Edit, Tab};
use crate::state::{Message, RECENT_RESULTS, State};
use crate::theme::{self, color, space};
use crate::widgets::focus::Focus;
use crate::widgets::{Kind, action, body, caption, cover, soft, tile, tip_above};

const TILE: f32 = 68.0;

pub fn view(state: &State) -> Element<'_, Message> {
    let materials: Vec<&Job> = state.finished_materials().take(RECENT_RESULTS).collect();
    if materials.is_empty() {
        let make = Some(edit(Edit::Tab(Tab::Material)));
        let content = column![
            body("There is no finished material yet"),
            soft("Walls and floors are covered with your materials. Make one and save it first."),
            action(Kind::Secondary, "Make a material", make).icon(Icon::SwatchBook).wide(),
        ];
        return container(content.spacing(space::S))
            .padding(space::M)
            .width(Fill)
            .style(theme::hint)
            .into();
    }
    let kit = &state.materials.kit;
    let title = |id: Option<JobId>| id.and_then(|id| state.jobs.get(id)).map(|job| &job.spec.title);
    let name = |title: &String| crate::format::plain(title, 24);
    let walls = pictures(state, &materials, Part::Walls, kit.walls);
    let same = kit.floors.is_none();
    let like_walls = edit(Edit::Cover(Part::Floors, None));
    let shade = if same { color::TEXT } else { color::TEXT_SOFT };
    let like_walls = Focus::press(
        tile(
            container(caption("Like the walls").color(shade).align_x(iced::Center)).center(Fill),
            same,
            like_walls.clone(),
        )
        .width(TILE)
        .height(TILE),
        Some(like_walls),
    );
    let floors = std::iter::once(like_walls.into()).chain(pictures(
        state,
        &materials,
        Part::Floors,
        kit.floors,
    ));
    let wrap = |tiles| row(tiles).spacing(space::S).wrap().vertical_spacing(space::S);
    column![
        setting("Walls", title(kit.walls).map(name), wrap(walls)),
        setting("Floors and stairs", title(kit.floors).map(name), wrap(floors.collect())),
    ]
    .spacing(space::L)
    .into()
}

fn pictures<'a>(
    state: &'a State,
    materials: &[&'a Job],
    part: Part,
    chosen: Option<JobId>,
) -> Vec<Element<'a, Message>> {
    let picture = |job: &&'a Job| {
        let message = edit(Edit::Cover(part, Some(job.id)));
        let content = container(cover(state.small_picture(job), Icon::SwatchBook)).padding(3);
        let tile = tile(content.center(Fill), chosen == Some(job.id), message.clone());
        tip_above(Focus::press(tile.width(TILE).height(TILE), Some(message)), &job.spec.title)
    };
    materials.iter().map(picture).collect()
}
