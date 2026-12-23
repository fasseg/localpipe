//! The picture to start from and what to do with it.

use iced::widget::{Space, column, container, row, stack};
use iced::{Alignment, Element, Fill};
use lucide_icons::Icon;

use super::section;
use crate::state::create::{CONTROL, Measured, Message as Edit, STRENGTH, Shown, Source};
use crate::state::images::Quality;
use crate::state::workflow::{MAX_PICTURES, Use};
use crate::state::{Menu, Message, OFFERED_RESULTS, State};
use crate::theme::{color, size, space};
use crate::view::{MENU_START, button_id, choose, line, menu};
use crate::widgets::focus::Focus;
use crate::widgets::{
    Kind, action, body, caption, cover, entry, field, gap, icon, icon_button, label, slide,
    spinner, tile, tip_above,
};

const USES: [(Use, Icon, &str, &str); 6] = [
    (Use::Change, Icon::Blend, "Change it", "Makes a new version of the whole picture."),
    (Use::Repaint, Icon::Brush, "Repaint", "Only changes the area that you paint over."),
    (Use::Edit, Icon::MessageSquareText, "Edit", "Does what you write and keeps the rest."),
    (Use::Pose, Icon::PersonStanding, "Pose", "Takes the pose of the people, nothing else."),
    (Use::Depth, Icon::Layers, "Depth", "Takes what is near and what is far away."),
    (Use::Outline, Icon::Spline, "Outline", "Takes the lines and shapes."),
];

pub fn view(state: &State) -> Element<'_, Message> {
    let form = &state.create;
    if form.sources.is_empty() {
        if form.importing.is_some() {
            return preparing();
        }
        let button = action(
            Kind::Secondary,
            "Start from a picture",
            Some(Message::OpenMenu(Menu::Picture(0))),
        )
        .icon(Icon::ImagePlus)
        .wide()
        .id(button_id(Menu::Picture(0)));
        return menu(state, Menu::Picture(0), button, 340.0, || picker(state, 0));
    }

    let uses = USES.map(|(purpose, symbol, name, help)| {
        let selected = form.purpose == purpose;
        let shade = if selected { color::ACCENT } else { color::TEXT_SOFT };
        let text = if selected { color::TEXT } else { color::TEXT_SOFT };
        let content = row![icon(symbol, 14.0).color(shade), caption(name).color(text)]
            .spacing(space::XS + 2.0)
            .align_y(Alignment::Center);
        let message = Message::Create(Edit::Use(purpose));
        let tile = tile(container(content).center(Fill), selected, message.clone());
        tip_above(Focus::press(tile.width(Fill).height(32), Some(message)), help)
    });
    let mut uses = uses.into_iter();
    let mut line = || row(uses.by_ref().take(3)).spacing(space::XS + 2.0);
    let uses = column![line(), line()].spacing(space::XS + 2.0);
    let help = USES.iter().find(|(purpose, ..)| *purpose == form.purpose).map(|(.., help)| *help);

    let pictures = pictures(state);
    let content = column![pictures, uses, help.map(caption), option(state)].spacing(space::S);
    let name = if form.purpose == Use::Edit { "Starting pictures" } else { "Starting picture" };
    section(name, None, content)
}

fn preparing<'a>() -> Element<'a, Message> {
    let content = row![spinner(size::ICON, color::TEXT_SOFT), label("Preparing the picture")];
    container(content.spacing(space::S).align_y(Alignment::Center))
        .center_x(Fill)
        .center_y(36)
        .into()
}

fn pictures(state: &State) -> Element<'_, Message> {
    let form = &state.create;
    if form.purpose == Use::Edit {
        let pictures = form.sources.iter().enumerate().map(|(index, source)| {
            let remove = Some(Message::Create(Edit::RemovePicture(index)));
            let remove = icon_button(Kind::Secondary, Icon::X, "Remove this picture", remove);
            let picture = stack![
                thumbnail(state, source, 84.0),
                container(remove).align_right(Fill).padding(space::XS)
            ];
            let name = if index == 0 { "1, sets the size".into() } else { (index + 1).to_string() };
            column![picture, caption(name)].spacing(space::XS).width(Fill).into()
        });
        let next = form.sources.len();
        let add = (next < MAX_PICTURES).then(|| {
            let add: Element<_> = if form.importing == Some(next) {
                container(spinner(20.0, color::TEXT_SOFT)).center_x(Fill).center_y(84).into()
            } else {
                let open = Message::OpenMenu(Menu::Picture(next));
                let symbol = icon(Icon::Plus, 20.0).color(color::TEXT_SOFT);
                let button = tile(container(symbol).center(Fill), false, open.clone());
                let button = Focus::press(button.width(Fill).height(84), Some(open));
                let button = button.id(button_id(Menu::Picture(next)));
                let button = tip_above(button, "Add another picture");
                menu(state, Menu::Picture(next), button, 340.0, move || picker(state, next))
            };
            column![add, caption("Optional")].spacing(space::XS).width(Fill)
        });
        let rest = (next + 1..MAX_PICTURES).map(|_| Space::new().width(Fill).into());
        return row(pictures).push(add).extend(rest).spacing(space::S).into();
    }

    let Some(source) = form.sources.first() else { return Space::new().into() };
    let about = match source.size {
        Measured::Known(width, height) => format!("{width} × {height}"),
        Measured::Pending => "Opening".into(),
        Measured::Failed => "The file is missing or damaged".into(),
    };
    let result = state.jobs.maker(std::path::Path::new(&source.path));
    let origin = if result.is_some() { "One of your images" } else { "Imported picture" };
    let replace = action(Kind::Secondary, "Replace", Some(Message::OpenMenu(Menu::Picture(0))))
        .height(28.0)
        .id(button_id(Menu::Picture(0)));
    let replace = menu(state, Menu::Picture(0), replace, 340.0, || picker(state, 0));
    let remove = Some(Message::Create(Edit::RemovePicture(0)));
    let text = column![
        body(origin),
        caption(about),
        if form.importing.is_some() { preparing_small() } else { replace },
    ];
    row![
        container(thumbnail(state, source, 76.0)).width(76),
        text.spacing(2).width(Fill),
        icon_button(Kind::Ghost, Icon::X, "Remove the picture", remove),
    ]
    .spacing(space::M)
    .into()
}

fn preparing_small<'a>() -> Element<'a, Message> {
    let content = row![spinner(14.0, color::TEXT_SOFT), caption("Preparing")];
    content.spacing(space::S).align_y(Alignment::Center).into()
}

fn thumbnail<'a>(state: &'a State, source: &Source, height: f32) -> Element<'a, Message> {
    let path = state.absolute(&source.path);
    let picture = state.images.ready(&path, Quality::Thumbnail);
    let symbol = if source.size == Measured::Failed { Icon::ImageOff } else { Icon::Image };
    container(cover(picture, symbol)).width(Fill).height(height).into()
}

/// The one setting that belongs to the chosen use.
fn option(state: &State) -> Option<Element<'_, Message>> {
    let form = &state.create;
    match form.purpose {
        Use::Change => {
            let word = match form.strength {
                ..0.3 => "Subtle",
                ..0.5 => "Slightly different",
                ..0.75 => "Clearly different",
                ..0.98 => "Very different",
                _ => "Completely new",
            };
            Some(amount(
                "How much to change",
                word,
                ("Subtle", "Completely new"),
                (STRENGTH, form.strength),
                Edit::Strength,
            ))
        }
        Use::Pose | Use::Depth | Use::Outline => {
            let word = match form.control {
                ..0.45 => "Loosely",
                ..0.7 => "Roughly",
                ..0.9 => "Closely",
                _ => "Exactly",
            };
            Some(amount(
                "How closely to follow it",
                word,
                ("Loosely", "Exactly"),
                (CONTROL, form.control),
                Edit::Control,
            ))
        }
        Use::Repaint => {
            let painted = form.mask.as_ref().is_some_and(|mask| !mask.is_empty());
            let (label, target) = match (form.shown == Shown::Mask, painted) {
                (true, _) => ("Show the result", Shown::Latest),
                (false, true) => ("Edit the painted area", Shown::Mask),
                (false, false) => ("Paint the area", Shown::Mask),
            };
            let symbol = if target == Shown::Mask { Icon::Brush } else { Icon::Image };
            let ready = form.mask.is_some().then_some(Message::Create(Edit::Show(target)));
            Some(action(Kind::Secondary, label, ready).icon(symbol).wide().height(32.0).into())
        }
        Use::Edit => None,
    }
}

fn amount<'a>(
    name: &'a str,
    word: &'a str,
    ends: (&'a str, &'a str),
    (range, value): (std::ops::RangeInclusive<f64>, f64),
    set: fn(f64) -> Edit,
) -> Element<'a, Message> {
    let hundredths = |value: f64| (value * 100.0).round() as i32;
    let range = hundredths(*range.start())..=hundredths(*range.end());
    let slider = slide(range, hundredths(value), 5, move |value| {
        Message::Create(set(f64::from(value) / 100.0))
    });
    let header = row![label(name), gap(), caption(word).color(color::TEXT)];
    let ends = row![caption(ends.0), gap(), caption(ends.1)];
    column![header.align_y(Alignment::Center), slider, ends].spacing(space::XS).into()
}

/// All ways to choose a picture.
fn picker(state: &State, index: usize) -> Element<'_, Message> {
    let choice = |symbol, text| {
        row![icon(symbol, size::ICON).color(color::TEXT_SOFT), body(text)]
            .spacing(space::M)
            .align_y(Alignment::Center)
    };
    let file = entry(
        choice(Icon::FolderOpen, "Choose a file"),
        Some(MENU_START),
        Some(choose(Message::PickPicture(index))),
    );
    let ready = !state.picture_path.trim().is_empty();
    let take = Message::ImportPath(index);
    let path = field("Or paste the path of a file", &state.picture_path, Message::PicturePath)
        .on_submit(take.clone());
    let path = row![
        path,
        icon_button(Kind::Secondary, Icon::ArrowRight, "Use this file", ready.then_some(take))
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);

    let recent: Vec<_> = state.recent().take(OFFERED_RESULTS).collect();
    let results = (!recent.is_empty()).then(|| {
        let tiles: Vec<Element<_>> = recent
            .iter()
            .map(|job| {
                let path = state.output(job);
                let picture = path.and_then(|p| state.images.ready(&p, Quality::Thumbnail));
                let message = choose(Message::TakeResult(index, job.id));
                let content = container(cover(picture, Icon::Image)).padding(3).center(Fill);
                let tile = tile(content, false, message.clone()).width(72).height(72);
                Focus::press(tile, Some(message)).into()
            })
            .collect();
        let tiles = row(tiles).spacing(space::S).wrap().vertical_spacing(space::S);
        column![
            container(line()).padding([space::XS, 0.0]),
            container(caption("Or take one of your latest images")).padding([0.0, space::XS]),
            tiles
        ]
        .spacing(space::S)
    });
    column![file, container(path).padding([space::XS, 0.0]), results].spacing(space::XS).into()
}
