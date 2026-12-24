//! Two pictures at the same place, to see what is different.

use std::borrow::Cow;

use iced::widget::{column, container, row, scrollable};
use iced::{Alignment, Element, Fill};
use lucide_icons::Icon;

use super::{line, zoom_controls};
use crate::state::compare::{Compare, Layout, Message as Change, Shot};
use crate::state::images::Quality;
use crate::state::made::{Made, file_of};
use crate::state::{Message, RECENT_RESULTS, State};
use crate::theme::{self, color, size, space};
use crate::widgets::focus::Focus;
use crate::widgets::stage::{Content, Stage};
use crate::widgets::{
    Kind, action, bar, body, caption, cover, gap, icon, icon_button, message, segmented, spinner,
    subtitle, tile, tip_above,
};

pub fn view(state: &State) -> Element<'_, Message> {
    let Some(compare) = &state.compare else { return column![].into() };
    let layout = |symbol, name, layout| {
        let message = Message::Compare(Change::Layout(layout));
        (Some(symbol), name, compare.layout == layout, message)
    };
    let close = Some(Message::Compare(Change::Close));
    let swap = Some(Message::Compare(Change::Swap));
    let zoom = compare.zoom;
    let step = move |inwards| Message::Compare(Change::Zoom(zoom.stepped(inwards)));
    let whole = Message::Compare(Change::Zoom(Default::default()));
    let header = row![
        subtitle("Compare"),
        segmented(
            [
                layout(Icon::SquareSplitHorizontal, "Divider", Layout::Divider),
                layout(Icon::Columns2, "Side by side", Layout::SideBySide),
            ],
            false
        ),
        icon_button(Kind::Ghost, Icon::ArrowLeftRight, "Swap left and right", swap),
        gap(),
        zoom_controls(zoom, step, whole),
        action(Kind::Secondary, "Done", close).icon(Icon::Check).height(32.0),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);
    let header = container(header).center_y(56).padding([0.0, space::L]);
    let stage = container(stage(state, compare)).padding(space::L).width(Fill).height(Fill);
    let content = column![header, line(), stage, names(state, compare), line(), others(state)];
    container(content).width(Fill).height(Fill).style(theme::fill(color::CANVAS)).into()
}

fn stage<'a>(state: &'a State, compare: &'a Compare) -> Element<'a, Message> {
    let load = |shot: &Shot| state.images.best(&state.absolute(&shot.path));
    let failed = |shot: &Shot| state.images.failed(&state.absolute(&shot.path));
    if failed(&compare.before) || failed(&compare.after) {
        let content = message(
            icon(Icon::ImageOff, 32.0).color(color::TEXT_MUTED).into(),
            "One of the pictures cannot be opened",
            "Choose another one below.",
        );
        return container(content).center(Fill).into();
    }
    let (Some(before), Some(after)) = (load(&compare.before), load(&compare.after)) else {
        return container(spinner(28.0, color::TEXT_SOFT)).center(Fill).into();
    };
    let content = match compare.layout {
        Layout::Divider => Content::Divided { before, after, at: compare.divider },
        Layout::SideBySide => Content::Beside { before, after },
    };
    let size = compare.after.size.or(compare.before.size).unwrap_or((1024, 1024));
    Stage::new(content, size, compare.zoom, |zoom| Message::Compare(Change::Zoom(zoom)))
        .on_divider(|at| Message::Compare(Change::Divider(at)))
        .into()
}

fn names<'a>(state: &'a State, compare: &'a Compare) -> Element<'a, Message> {
    let name = |shot: &'a Shot| {
        let maker = state.jobs.maker(std::path::Path::new(&shot.path)).and_then(Made::of);
        let about = match (&shot.about, maker, shot.size) {
            (Some(about), ..) => about.clone(),
            (_, Some(made), _) => made.summary(),
            (_, None, Some((width, height))) => format!("{width} × {height}"),
            (_, None, None) => "Imported picture".into(),
        };
        (body(shot.name.as_ref()), caption(about))
    };
    let (left, left_about) = name(&compare.before);
    let (right, right_about) = name(&compare.after);
    let content = row![
        column![left, left_about].spacing(2),
        gap(),
        column![right, right_about].spacing(2).align_x(Alignment::End),
    ];
    container(content).padding([space::S, space::L]).style(theme::fill(color::WINDOW)).into()
}

/// Results to compare with instead.
fn others(state: &State) -> Element<'_, Message> {
    let Some(compare) = &state.compare else { return column![].into() };
    let after = &compare.after.path;
    let among = compare.among.iter().flatten().filter_map(|id| state.jobs.get(*id));
    let recent = compare.among.is_none().then(|| state.recent().take(RECENT_RESULTS));
    let jobs = among.chain(recent.into_iter().flatten());
    let tiles: Vec<Element<_>> = jobs
        .filter(|job| file_of(job).is_some_and(|path| path.to_string_lossy() != after.as_str()))
        .filter_map(|job| {
            let shot = match compare.among {
                Some(_) => state.test_shot(job)?,
                None => state.shot(job, "Other picture")?,
            };
            let help = shot.about.as_ref().map(|_| shot.name.to_string());
            let picture = state.images.ready(&state.output(job)?, Quality::Thumbnail);
            let selected = shot.path == compare.before.path;
            let message = Message::Compare(Change::With(shot));
            let content = container(cover(picture, Icon::Image)).padding(4).center(Fill);
            let tile = tile(content, selected, message.clone()).width(64).height(64);
            let tile = Focus::press(tile, Some(message));
            let help = help.map_or_else(|| job.spec.title.as_str().into(), Cow::from);
            Some(tip_above(tile, help))
        })
        .collect();
    let what = if compare.among.is_some() { "Another version" } else { "Another result" };
    let label = column![body("Compare with").size(size::LABEL), caption(what)];
    let tiles = scrollable(container(row(tiles).spacing(space::S)).padding([space::M, 0.0]))
        .direction(scrollable::Direction::Horizontal(bar()))
        .style(theme::scrollbar)
        .width(Fill);
    let content = row![label.spacing(2), tiles].spacing(space::L).align_y(Alignment::Center);
    container(content).padding([0.0, space::L]).style(theme::fill(color::WINDOW)).into()
}
