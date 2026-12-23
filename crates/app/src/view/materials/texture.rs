//! Step 1: describe the surface or bring a photo of it.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, row, text_editor};
use iced::{Alignment, Element, Fill};
use lucide_icons::Icon;

use super::{edit, setting};
use crate::state::create::{Measured, Source};
use crate::state::images::Quality;
use crate::state::materials::Message as Edit;
use crate::state::materials::texture::{
    From, Kind as Surface, MAX_TEXTURES, Message as Change, Way,
};
use crate::state::{Message, OFFERED_RESULTS, State};
use crate::theme::{self, color, size, space};
use crate::view::create::Fit;
use crate::view::steps::choices;
use crate::widgets::focus::Focus;
use crate::widgets::{
    Kind, action, body, caption, cover, field, gap, icon_button, label, note, segmented, spinner,
    tile,
};

fn change(message: Change) -> Message {
    edit(Edit::Texture(message))
}

pub fn view(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.materials.form;
    let from = [("Describe it", From::Words), ("Use a photo", From::Photo)]
        .map(|(name, from)| (None, name, form.from == from, change(Change::From(from))));
    let photo = (form.from == From::Photo).then(|| photo(state));
    let kinds =
        Surface::ALL.map(|kind| (kind.name(), form.kind == kind, change(Change::Kind(kind))));
    let kinds = setting("What is it?", None, choices(kinds, 3, 34.0));
    let way = (form.from == From::Photo).then(|| way(form.way));

    let repeats =
        [("In all directions", false), ("Only sideways", true)].map(|(name, sideways)| {
            (None, name, form.sideways == sideways, change(Change::Sideways(sideways)))
        });
    let about = if form.sideways {
        "For walls with a top and a bottom, such as a skirting board."
    } else {
        "For everything that covers large areas."
    };
    let repeats = column![segmented(repeats, true), caption(about)].spacing(space::S);
    column![
        segmented(from, true),
        photo,
        way,
        kinds,
        words(state, fit),
        setting("Repeats", None, repeats),
        count(form.images),
    ]
    .spacing(fit.pick(space::L, space::M))
    .into()
}

pub fn placeholder(kind: Surface) -> &'static str {
    match kind {
        Surface::Ground => "For example: dry forest floor with leaves and small twigs",
        Surface::Wall => "For example: old red bricks with light mortar",
        Surface::Wood => "For example: weathered oak floor boards",
        Surface::Metal => "For example: riveted steel plates with some rust",
        Surface::Fabric => "For example: coarse grey linen",
        Surface::Rock => "For example: rough grey granite with cracks",
    }
}

fn words(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.materials.form;
    let editor = text_editor(&form.words)
        .placeholder(placeholder(form.kind))
        .on_action(|action| change(Change::Words(action)))
        .key_binding(|press| {
            let enter = press.key == Key::Named(Named::Enter);
            if enter && press.modifiers == Modifiers::CTRL {
                Some(text_editor::Binding::Custom(Message::Generate))
            } else {
                text_editor::Binding::from_key_press(press)
            }
        })
        .size(size::BODY)
        .line_height(1.45)
        .padding(fit.pick(space::M, 10.0))
        .height(fit.pick(88.0, 68.0))
        .style(theme::editor);
    let (name, tip) = match form.from {
        From::Words => (
            "What does it look like?",
            "Only the surface itself. Even light and a view from the front are added for you.",
        ),
        From::Photo => ("What does the photo show?", "Only the surface, not what is around it."),
    };
    column![label(name), editor, caption(tip)].spacing(space::S).into()
}

fn way<'a>(current: Way) -> Element<'a, Message> {
    let ways = [("Paint it anew", Way::Paint), ("Repair the edges", Way::Repair)]
        .map(|(name, way)| (None, name, current == way, change(Change::Way(way))));
    let about = match current {
        Way::Paint => {
            "Straightens the view and removes shadows and things that do not belong. Details can \
             change."
        }
        Way::Repair => {
            "Keeps the picture and only makes its edges fit. For photos that are flat and evenly \
             lit. Uses the square in the middle."
        }
    };
    let content = column![segmented(ways, true), caption(about)].spacing(space::S);
    setting("What should happen to it?", None, content)
}

fn count<'a>(count: u32) -> Element<'a, Message> {
    let set = |count| change(Change::Images(count));
    let less = (count > 1).then(|| set(count - 1));
    let more = (count < MAX_TEXTURES).then(|| set(count + 1));
    row![
        label("Textures to choose from"),
        gap(),
        icon_button(Kind::Secondary, Icon::Minus, "One less", less),
        container(body(count.to_string())).center_x(40),
        icon_button(Kind::Secondary, Icon::Plus, "One more", more),
    ]
    .align_y(Alignment::Center)
    .into()
}

fn photo(state: &State) -> Element<'_, Message> {
    let page = &state.materials;
    if page.importing {
        let content = row![spinner(size::ICON, color::TEXT_SOFT), label("Opening the picture")];
        return content.spacing(space::S).align_y(Alignment::Center).into();
    }
    if let Some(photo) = &page.form.photo {
        return chosen(state, photo);
    }
    let file = action(Kind::Secondary, "Choose a file", Some(edit(Edit::PickFile)));
    let file = file.icon(Icon::FolderOpen).wide();
    let ready = !state.picture_path.trim().is_empty();
    let take = edit(Edit::ImportPath);
    let path = field("Or paste the path of a file", &state.picture_path, Message::PicturePath)
        .on_submit(take.clone());
    let use_it =
        icon_button(Kind::Secondary, Icon::ArrowRight, "Use this file", ready.then_some(take));
    let path = row![path, use_it].spacing(space::S).align_y(Alignment::Center);
    let drop = caption("You can also drop a picture on this window.");

    let recent: Vec<Element<_>> = state
        .recent()
        .take(OFFERED_RESULTS)
        .map(|job| {
            let message = edit(Edit::TakePicture(job.id));
            let content = container(cover(state.small_picture(job), Icon::Image));
            let tile = tile(content.padding(3).center(Fill), false, message.clone());
            Focus::press(tile.width(52).height(52), Some(message)).into()
        })
        .collect();
    let recent = (!recent.is_empty()).then(|| {
        let tiles = row(recent).spacing(space::S).wrap().vertical_spacing(space::S);
        column![label("Or one of your latest images"), tiles].spacing(space::S)
    });
    let ways = column![file, path, drop].spacing(space::S);
    column![ways, recent].spacing(space::L).into()
}

fn chosen<'a>(state: &'a State, photo: &Source) -> Element<'a, Message> {
    let is_result = state.jobs.maker(std::path::Path::new(&photo.path)).is_some();
    let origin = if is_result { "One of your pictures" } else { "Your photo" };
    let (about, symbol) = match photo.size {
        Measured::Pending => ("Opening".into(), Icon::Image),
        Measured::Failed => ("The file is missing or damaged".into(), Icon::ImageOff),
        Measured::Known(width, height) => (format!("{width} × {height}"), Icon::Image),
    };
    let picture = state.images.ready(&state.absolute(&photo.path), Quality::Full);
    let small = matches!(photo.size, Measured::Known(w, h) if w.min(h) < 768);
    let small = small.then(|| {
        let text = "This picture is small, so the texture gets blurred.";
        note(Icon::TriangleAlert, color::TEXT, text)
    });
    let other = Some(change(Change::NoPhoto));
    let content = row![
        container(cover(picture, symbol)).width(56).height(56),
        column![body(origin), caption(about), small].spacing(2).width(Fill),
        icon_button(Kind::Ghost, Icon::X, "Choose another one", other),
    ];
    let content = content.spacing(space::M).align_y(Alignment::Center);
    container(content).padding(space::S).width(Fill).style(theme::hint).into()
}
