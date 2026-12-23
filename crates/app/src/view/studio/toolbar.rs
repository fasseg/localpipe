//! How the model on the stage is looked at.

use iced::widget::{column, container, responsive, row};
use iced::{Alignment, Element, Fill};
use lp_viewport::{Model, Shading, Side, View};
use lucide_icons::Icon;

use super::{Edit, edit};
use crate::state::{Menu, Message, State};
use crate::theme::{self, color, size, space};
use crate::view::{MENU_START, button_id, choose, menu};
use crate::widgets::{
    Kind, action, body, caption, entry, icon, icon_button, icon_menu, label, segmented, slide,
};

const HEIGHT: f32 = 52.0;
/// The words next to the symbols do not fit below this.
const NARROW: f32 = 620.0;

const SHADINGS: [(Shading, &str, &str); 7] = [
    (Shading::Lit, "Finished", "With light and all materials, as in a game"),
    (Shading::Clay, "Clay", "Plain grey, to judge the shape"),
    (Shading::Colour, "Colour only", "The painted texture without light"),
    (Shading::Normals, "Fine relief", "Small bumps that exist only in the texture"),
    (Shading::Roughness, "Roughness", "Bright is dull, dark is shiny"),
    (Shading::Metallic, "Metal", "Bright parts are metal"),
    (Shading::Uv, "Texture layout", "The texture as a flat picture"),
];
const SIDES: [(Side, &str); 7] = [
    (Side::Corner, "From the corner"),
    (Side::Front, "From the front"),
    (Side::Back, "From the back"),
    (Side::Left, "From the left"),
    (Side::Right, "From the right"),
    (Side::Top, "From above"),
    (Side::Bottom, "From below"),
];
const LEVELS: [&str; 6] = ["Full", "2", "3", "4", "5", "6"];

/// Keeps its height while there is no model, so that nothing jumps.
pub fn view<'a>(state: &'a State, model: Option<&'a Model>) -> Element<'a, Message> {
    frame(responsive(move |area| {
        let tools = model.map(|model| tools(state, model, area.width < NARROW));
        container(tools).center_y(Fill).into()
    }))
}

pub fn frame<'a>(tools: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(tools)
        .height(HEIGHT)
        .padding([0.0, space::L])
        .style(theme::fill(color::WINDOW))
        .into()
}

fn tools<'a>(state: &'a State, model: &'a Model, narrow: bool) -> Element<'a, Message> {
    let view = state.studio.view;
    let tools = Tools {
        state,
        view,
        set: |view| edit(Edit::View(view)),
        look: |side| edit(Edit::From3d(side)),
        fit: edit(Edit::Fit),
    };
    let wireframe = View { wireframe: !view.wireframe, ..view };
    let grid = View { grid: !view.grid, ..view };
    let collision = (model.collision_shapes() > 0).then(|| {
        let help = "Collision: the simple shapes that things bump into";
        let change = View { collision: !view.collision, ..view };
        tools.toggle(view.collision, Icon::Shield, help, change)
    });
    let count = model.levels().len();
    let levels = (count > 1).then(|| {
        let shown = view.level.min(count - 1);
        let levels = LEVELS.iter().take(count).enumerate().map(|(level, name)| {
            (None, *name, level == shown, edit(Edit::View(View { level, ..view })))
        });
        let name = (!narrow).then(|| label("Detail"));
        row![name, segmented(levels, false)].spacing(space::S).align_y(Alignment::Center)
    });
    row![
        tools.shading(&SHADINGS, narrow),
        tools.toggle(view.wireframe, Icon::Triangle, "Triangles: draws their outlines", wireframe),
        tools.toggle(view.grid, Icon::Grid2x2, "Ground: a grid with lines every metre", grid),
        collision,
        tools.light(),
        crate::widgets::gap(),
        levels,
        tools.sides(),
        tools.fit("Show the whole model (0)"),
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center)
    .into()
}

/// The parts that every page with a 3D model has.
pub struct Tools<'a> {
    pub state: &'a State,
    pub view: View,
    pub set: fn(View) -> Message,
    pub look: fn(Side) -> Message,
    pub fit: Message,
}

impl<'a> Tools<'a> {
    pub fn toggle(
        &self,
        on: bool,
        symbol: Icon,
        help: &'a str,
        change: View,
    ) -> Element<'a, Message> {
        let kind = if on { Kind::On } else { Kind::Ghost };
        icon_button(kind, symbol, help, Some((self.set)(change)))
    }

    pub fn fit(&self, help: &'a str) -> Element<'a, Message> {
        icon_button(Kind::Ghost, Icon::Maximize, help, Some(self.fit.clone()))
    }

    pub fn shading(
        &self,
        shadings: &'static [(Shading, &'static str, &'static str)],
        narrow: bool,
    ) -> Element<'a, Message> {
        let (view, set) = (self.view, self.set);
        let current = shadings.iter().find(|(shading, ..)| *shading == view.shading);
        let name = current.map_or("Finished", |(_, name, _)| name);
        let open = Some(Message::OpenMenu(Menu::Shading));
        let button = action(Kind::Secondary, name, open).height(32.0).id(button_id(Menu::Shading));
        let button = if narrow { button } else { button.icon(Icon::Eye) };
        menu(self.state, Menu::Shading, button, 320.0, move || {
            let lines = shadings.iter().map(|(shading, name, about)| {
                let selected = *shading == view.shading;
                let mark = selected.then(|| icon(Icon::Check, size::ICON).color(color::ACCENT));
                let text = column![body(*name), caption(*about)].spacing(2).width(Fill);
                let line = row![text, mark].spacing(space::S).align_y(Alignment::Center);
                let message = set(View { shading: *shading, ..view });
                entry(line, selected.then_some(MENU_START), Some(choose(message)))
            });
            column(lines).into()
        })
    }

    pub fn light(&self) -> Element<'a, Message> {
        let (view, set) = (self.view, self.set);
        let open = Message::OpenMenu(Menu::Light);
        let kind = if self.state.is_open(Menu::Light) { Kind::On } else { Kind::Ghost };
        let id = button_id(Menu::Light);
        let button = icon_menu(kind, Icon::Sun, "Direction of the light", id, open);
        menu(self.state, Menu::Light, button, 260.0, move || {
            let degrees = view.light.round() as i32;
            let slider = slide(-180..=180, degrees, 15, move |light| {
                set(View { light: light as f32, ..view })
            });
            let content = column![label("Turn the light around it"), slider.id(MENU_START)];
            container(content.spacing(space::S)).padding(space::S).into()
        })
    }

    pub fn sides(&self) -> Element<'a, Message> {
        let look = self.look;
        let open = Message::OpenMenu(Menu::Side);
        let kind = if self.state.is_open(Menu::Side) { Kind::On } else { Kind::Ghost };
        let id = button_id(Menu::Side);
        let button = icon_menu(kind, Icon::Rotate3d, "Look from another side", id, open);
        menu(self.state, Menu::Side, button, 200.0, move || {
            let lines = SIDES.iter().enumerate().map(|(index, (side, name))| {
                let message = choose(look(*side));
                entry(body(*name), (index == 0).then_some(MENU_START), Some(message))
            });
            column(lines).into()
        })
    }
}
