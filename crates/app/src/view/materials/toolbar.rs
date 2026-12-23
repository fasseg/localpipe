//! What the stage shows: the material on a body, one of its maps, or building pieces.

use iced::widget::{column, container, responsive, row};
use iced::{Alignment, Element, Fill};
use lp_viewport::{Body, Model, Shading, View};
use lucide_icons::Icon;

use super::edit;
use crate::state::materials::{Map, Message as Edit, Tab};
use crate::state::{Menu, Message, State};
use crate::theme::{color, size, space};
use crate::view::studio::toolbar::{self, Tools};
use crate::view::{MENU_START, button_id, choose, menu};
use crate::widgets::{Kind, action, body, caption, entry, gap, icon, segmented, soft};

const MAPS: [(Option<Map>, &str, &str); 6] = [
    (None, "Finished", "With light and all maps, as in a game"),
    (Some(Map::Colour), "Colour", "The texture without light"),
    (Some(Map::Relief), "Relief", "Small bumps, as colours that say where they face"),
    (Some(Map::Height), "Height", "Bright is high, dark is deep"),
    (Some(Map::Roughness), "Roughness", "Bright is dull, dark is shiny"),
    (Some(Map::Gaps), "Shading in the gaps", "Dark where little light gets in"),
];
/// Those of the 3D page that say something about pieces.
const SHADINGS: [(Shading, &str, &str); 3] = [
    (Shading::Lit, "Finished", "With light and materials, as in a game"),
    (Shading::Clay, "Clay", "Plain grey, to judge the shape"),
    (Shading::Colour, "Colour only", "The textures without light"),
];
const NARROW: f32 = 560.0;

pub fn view<'a>(state: &'a State, model: Option<&'a Model>) -> Element<'a, Message> {
    toolbar::frame(responsive(move |area| {
        let narrow = area.width < NARROW;
        let tools = match state.materials.tab {
            Tab::Material => material(state, narrow),
            Tab::Pieces => pieces(state, model, narrow),
        };
        container(tools).center_y(Fill).into()
    }))
}

fn material(state: &State, narrow: bool) -> Element<'_, Message> {
    let page = &state.materials;
    let has_maps = state.stage_solid().is_some();
    let flat = state.stage_picture().is_some();
    let bodies = [("Ball", Body::Ball), ("Block", Body::Block), ("Ground", Body::Ground)];
    let bodies = has_maps.then(|| {
        let bodies = bodies
            .map(|(name, body)| (None, name, !flat && page.body() == body, edit(Edit::Body(body))));
        segmented(bodies, false)
    });
    let maps = has_maps.then(|| maps(state, narrow));
    let about = (!has_maps && !narrow)
        .then(|| soft("Copies next to each other show whether the edges fit"));
    let content = row![bodies, maps, about].spacing(space::S);
    let content = if flat {
        let several = if state.is_sideways() { "3 × 1" } else { "3 × 3" };
        let copies = [(several, true), ("1 × 1", false)]
            .map(|(name, on)| (None, name, page.once != on, edit(Edit::Repeated(on))));
        content.push(gap()).push(segmented(copies, false))
    } else {
        let tools = tools(state);
        content.push(gap()).push(
            row![tools.light(), tools.sides(), tools.fit("Show all of it (0)")].spacing(space::XS),
        )
    };
    content.align_y(Alignment::Center).into()
}

fn tools(state: &State) -> Tools<'_> {
    Tools {
        state,
        view: state.materials.seen().view,
        set: |view| edit(Edit::View(view)),
        look: |side| edit(Edit::From3d(side)),
        fit: edit(Edit::Fit),
    }
}

fn maps(state: &State, narrow: bool) -> Element<'_, Message> {
    let alone = state.materials.alone;
    let current = MAPS.iter().find(|(map, ..)| *map == alone);
    let name = match current {
        Some((Some(Map::Gaps), ..)) if narrow => "Gaps",
        Some((_, name, _)) => name,
        None => "Finished",
    };
    let open = Some(Message::OpenMenu(Menu::Map));
    let button = action(Kind::Secondary, name, open).height(32.0).id(button_id(Menu::Map));
    menu(state, Menu::Map, button, 320.0, move || {
        let lines = MAPS.iter().map(|(map, name, about)| {
            let selected = *map == alone;
            let mark = selected.then(|| icon(Icon::Check, size::ICON).color(color::ACCENT));
            let text = column![body(*name), caption(*about)].spacing(2).width(Fill);
            let line = row![text, mark].spacing(space::S).align_y(Alignment::Center);
            // A material that lost its maps only has some of them left.
            let there = map.is_none_or(|map| state.map_file(map).is_some());
            let message = there.then(|| choose(edit(Edit::Alone(*map))));
            entry(line, selected.then_some(MENU_START), message)
        });
        column(lines).into()
    })
}

fn pieces<'a>(state: &'a State, model: Option<&'a Model>, narrow: bool) -> Element<'a, Message> {
    let page = &state.materials;
    let tools = tools(state);
    let is_built = model.is_some_and(|model| model.collision_shapes() > 0);
    let shown = is_built.then(|| {
        let (all, sample) =
            if narrow { ("Pieces", "House") } else { ("All pieces", "Example house") };
        let shown = [(sample, false), (all, true)]
            .map(|(name, apart)| (None, name, page.apart == apart, edit(Edit::Apart(apart))));
        segmented(shown, false)
    });
    let shading = is_built.then(|| tools.shading(&SHADINGS, narrow));
    let collision = is_built.then(|| {
        let view = tools.view;
        let help = "Collision: the simple shapes that things bump into";
        tools.toggle(
            view.collision,
            Icon::Shield,
            help,
            View { collision: !view.collision, ..view },
        )
    });
    let rest = model.is_some().then(|| {
        row![tools.light(), tools.sides(), tools.fit("Show all of it (0)")].spacing(space::XS)
    });
    row![shown, shading, collision, gap(), rest].spacing(space::S).align_y(Alignment::Center).into()
}
