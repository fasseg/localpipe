//! Step 1: the pictures to learn from.

use iced::widget::{Space, column, container, responsive, row, stack};
use iced::{Alignment, Element, Fill};
use lp_core::training::{FEWEST_PICTURES, GOOD_PICTURES, TrainingPicture};
use lucide_icons::Icon;

use super::edit;
use crate::state::images::{Key, Picture, Quality, Slot};
use crate::state::training::{Message as Edit, Open, SMALL};
use crate::state::{List, Message, State};
use crate::theme::{self, color, size, space};
use crate::view::create::canvas::centred;
use crate::view::list_id;
use crate::widgets::{
    Kind, action, body, caption, cover, icon, icon_button, message, note, scroll, soft, spinner,
};

/// Narrow enough for three of them in a small window.
const NARROWEST: f32 = 132.0;

pub fn view<'a>(open: &Open) -> Element<'a, Message> {
    let choose = action(Kind::Secondary, "Choose files", Some(edit(Edit::PickFiles)));
    let choose = choose.icon(Icon::FolderOpen).wide();
    let ways = column![
        choose,
        caption(
            "You can also drop pictures on this window, or select some in the Library and press \
             \"Use for a LoRA\"."
        )
    ];
    let tip = |text: &'static str| row![caption("·"), caption(text).width(Fill)].spacing(space::S);
    let tips = column![
        body("Good pictures"),
        tip("10 to 30 are good. More are not better."),
        tip("Always the same character, object or style."),
        tip("Everything else different: place, light, pose and distance."),
        tip("Sharp and at least 512 pixels wide and high."),
    ];
    let reading = open.import.is_busy().then(|| {
        let left = open.import.left();
        let text =
            if left == 1 { "1 picture left".into() } else { format!("{left} pictures left") };
        row![spinner(size::ICON, color::TEXT_SOFT), soft(text)]
            .spacing(space::S)
            .align_y(Alignment::Center)
    });
    let report = (!open.import.is_busy()).then(|| report(open)).flatten();
    column![ways.spacing(space::S), reading, report, tips.spacing(space::XS)]
        .spacing(space::L)
        .into()
}

/// What was wrong with some of the files.
fn report<'a>(open: &Open) -> Option<Element<'a, Message>> {
    let lines = open.import.report();
    if lines.is_empty() {
        return None;
    }
    let lines = lines.into_iter().map(|line| note(Icon::Info, color::TEXT_SOFT, line));
    let close = icon_button(Kind::Ghost, Icon::X, "Close", Some(edit(Edit::CloseReport)));
    let content = row![column(lines).spacing(space::S).width(Fill), close].spacing(space::S);
    Some(container(content).padding(space::M).width(Fill).style(theme::hint).into())
}

pub fn stage<'a>(state: &'a State, open: &'a Open) -> Element<'a, Message> {
    let pictures = &open.now.pictures;
    if pictures.is_empty() {
        let content = message(
            icon(Icon::ImagePlus, 36.0).color(color::TEXT_MUTED).into(),
            "What should it learn?",
            "Drop pictures of one character, one object or one style here, or choose files. Text \
             files with the same names are used as descriptions.",
        )
        .push(Space::new().height(space::S))
        .push(
            action(Kind::Secondary, "Choose files", Some(edit(Edit::PickFiles)))
                .icon(Icon::FolderOpen),
        );
        return container(centred(content))
            .width(Fill)
            .height(Fill)
            .style(theme::fill(color::CANVAS))
            .into();
    }
    let grid = responsive(move |area| {
        let gap = space::M;
        let inner = area.width - 2.0 * space::L;
        let columns = (((inner + gap) / (NARROWEST + gap)) as usize).max(1);
        let side = ((inner - gap * (columns - 1) as f32) / columns as f32).floor();
        let rows = pictures.chunks(columns).map(|pictures| {
            row(pictures.iter().map(|picture| cell(state, picture, side))).spacing(gap).into()
        });
        let rows = container(column(rows).spacing(gap)).padding([0.0, space::L]);
        let rows = column![rows, Space::new().height(space::L)];
        scroll(rows).id(list_id(List::TrainingPictures)).height(Fill).into()
    });
    let count = pictures.len();
    let small = pictures.iter().filter(|picture| is_small(picture)).count();
    let heading = match count {
        1 => format!("1 picture, at least {FEWEST_PICTURES} are needed"),
        ..FEWEST_PICTURES => format!("{count} pictures, at least {FEWEST_PICTURES} are needed"),
        ..GOOD_PICTURES => format!("{count} pictures, 10 to 30 are better"),
        _ => format!("{count} pictures"),
    };
    let small = (small > 0).then(|| {
        let text = match small {
            1 => "1 is small and gives less detail".into(),
            small => format!("{small} are small and give less detail"),
        };
        row![icon(Icon::TriangleAlert, 14.0).color(color::TEXT_SOFT), caption(text)]
            .spacing(space::XS)
            .align_y(Alignment::Center)
    });
    let heading = row![soft(heading).width(Fill), small].spacing(space::M);
    let heading = container(heading.align_y(Alignment::Center));
    let content = column![heading.center_y(52).padding([0.0, space::L]), grid];
    container(content).width(Fill).height(Fill).style(theme::fill(color::CANVAS)).into()
}

fn is_small(picture: &TrainingPicture) -> bool {
    picture.size.0.min(picture.size.1) < SMALL
}

/// The small version of a picture of the training, or a symbol that says why there is none.
pub fn thumbnail<'a>(state: &'a State, file: &str) -> (Option<&'a Picture>, Icon) {
    let path = state.absolute(file);
    let slot = state.images.get(&Key::File(path.clone(), Quality::Thumbnail));
    let symbol = if matches!(slot, Some(Slot::Failed)) { Icon::ImageOff } else { Icon::Image };
    (state.images.ready(&path, Quality::Thumbnail), symbol)
}

fn cell<'a>(state: &'a State, picture: &'a TrainingPicture, side: f32) -> Element<'a, Message> {
    let (shown, symbol) = thumbnail(state, &picture.file);
    let remove = Some(edit(Edit::RemovePicture(picture.file.clone())));
    let remove = icon_button(Kind::Secondary, Icon::X, "Take it out of this LoRA", remove);
    let remove = container(remove).align_right(Fill).padding(space::XS + 2.0);
    let (width, height) = picture.size;
    let small = is_small(picture);
    let mark = small.then(|| icon(Icon::TriangleAlert, 12.0).color(color::TEXT));
    let about =
        if small { format!("Small, {width} × {height}") } else { format!("{width} × {height}") };
    let about = row![mark, caption(about)].spacing(space::XS).align_y(Alignment::Center);
    let image = stack![cover(shown, symbol), remove];
    column![container(image).width(side).height(side), about].spacing(space::XS).width(side).into()
}
