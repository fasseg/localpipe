//! All finished images, 3D models and materials.

use iced::widget::{Space, column, container, hover, row, stack, text};
use iced::{Alignment, Element, Fill, Theme, border};
use lp_core::{Job, JobId};
use lucide_icons::Icon;

use super::{actions, dropdown, line, list_id, special_symbol, upright_line};
use crate::format;
use crate::state::library::{CELLS, Message as Change, Show};
use crate::state::made::{Made, is_model};
use crate::state::materials::item::{Item, Kind as Kinds};
use crate::state::workflow::Task;
use crate::state::{List, Menu, Message, Page, State};
use crate::theme::{self, color, radius, size, space};
use crate::widgets::focus::Focus;
use crate::widgets::{
    Gallery, Kind, action, body, caption, chip, cover, field, gallery, gap, icon, icon_button,
    label, message, scroll, segmented, soft, subtitle, tile,
};

mod asset;
mod material;

const PANEL_WIDTH: f32 = 312.0;

pub fn view(state: &State) -> Element<'_, Message> {
    let library = &state.library;
    if library.total == 0 {
        let create = action(Kind::Primary, "Make an image", Some(Message::Go(Page::Create)));
        let content = message(
            icon(Icon::Images, 36.0).color(color::TEXT_MUTED).into(),
            "Your images are collected here",
            "Everything you make is kept here until you delete it.",
        )
        .push(Space::new().height(space::S))
        .push(create.icon(Icon::WandSparkles));
        return container(content).center(Fill).into();
    }
    let grid: Element<_> = if library.shown.is_empty() {
        let clear = Some(Message::Library(Change::ClearFilters));
        let content = message(
            icon(Icon::SearchX, 32.0).color(color::TEXT_MUTED).into(),
            "Nothing found",
            "Nothing in the library fits what you are looking for.",
        )
        .push(Space::new().height(space::S))
        .push(action(Kind::Secondary, "Show everything", clear));
        container(content).center(Fill).into()
    } else {
        let settings = Gallery {
            id: list_id(List::Library),
            grid: library.grid,
            cells: CELLS,
            count: library.shown.len(),
            on_scroll: |offset| Message::Library(Change::Scrolled(offset)),
            on_resize: |area| Message::Library(Change::Resized(area)),
            end: None,
        };
        gallery(settings, |index| {
            let job = library.shown.get(index).and_then(|id| state.jobs.get(*id));
            job.map_or_else(|| Space::new().into(), |job| picture(state, job))
        })
    };
    let panel: Option<Element<_>> = match library.selected[..] {
        [] => None,
        [only] => state.jobs.get(only).map(|job| details(state, job)),
        _ => Some(selection(state)),
    };
    let panel = panel.map(|panel| {
        let panel = container(panel).width(PANEL_WIDTH).height(Fill);
        row![upright_line(), panel.style(theme::fill(color::PANEL))]
    });
    column![filters(state), line(), row![container(grid).width(Fill).height(Fill), panel]].into()
}

fn filters(state: &State) -> Element<'_, Message> {
    let library = &state.library;
    let search = field("Search", &library.search, |text| Message::Library(Change::Search(text)));
    let show = [
        ("All", Show::All),
        ("Pictures", Show::Pictures),
        ("3D models", Show::Models),
        ("Materials", Show::Materials),
    ];
    let show = show.map(|(name, show)| {
        (None, name, library.show == show, Message::Library(Change::Show(show)))
    });
    let kind = if library.favourites { Kind::On } else { Kind::Secondary };
    let favourites = Message::Library(Change::Favourites);
    let name = library.model.as_ref().map_or("All image models", |base| state.base_name(base));
    let models = dropdown(state, Menu::LibraryModel, name, 260.0, || {
        let all = ("All image models".to_owned(), library.model.is_none(), None);
        let models = library.models.iter().map(|base| {
            let selected = library.model.as_ref() == Some(base);
            (state.base_name(base).to_owned(), selected, Some(base.clone()))
        });
        let choice =
            |(name, selected, base)| (name, selected, Message::Library(Change::Model(base)));
        std::iter::once(all).chain(models).map(choice).collect()
    });
    let count = if library.is_filtered() {
        format!("{} of {}", library.shown.len(), library.total)
    } else {
        items(library.total)
    };
    let clear = library.is_filtered().then(|| {
        let clear = Some(Message::Library(Change::ClearFilters));
        icon_button(Kind::Ghost, Icon::X, "Show everything", clear)
    });
    let content = row![
        container(search).width(Fill).max_width(320),
        segmented(show, false),
        icon_button(kind, Icon::Heart, "Only favourites", Some(favourites)),
        container(models).width(180),
        gap(),
        caption(count),
        clear,
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);
    container(content).center_y(60).padding([0.0, space::L]).into()
}

fn picture<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    let selected = state.library.selected.contains(&job.id);
    let several = state.library.selected.len() > 1;
    let missing = state.output(job).is_none_or(|path| state.images.failed(&path));
    let special = special_symbol(job);
    let symbol = special.unwrap_or(if missing { Icon::ImageOff } else { Icon::Image });
    let content = container(cover(state.small_picture(job), symbol)).padding(3);
    let click = Message::Library(Change::Click(job.id));
    let tile = tile(content.center(Fill), selected, click.clone()).width(Fill).height(Fill);
    let tile = Focus::press(tile, Some(click));

    let badge = |symbol, shade| {
        container(icon(symbol, 14.0).color(shade)).center(24).style(|_: &Theme| {
            container::Style::default()
                .background(color::WINDOW.scale_alpha(0.8))
                .border(border::rounded(radius::S))
        })
    };
    let heart = job.favourite.then(|| {
        let heart = container(badge(Icon::Heart, color::ACCENT));
        heart.align_right(Fill).align_bottom(Fill).padding(space::S)
    });
    let mark = |checked: bool| {
        let symbol = if checked { Icon::SquareCheck } else { Icon::Square };
        let shade = if checked { color::ACCENT } else { color::TEXT };
        let mark = iced::widget::button(badge(symbol, shade))
            .padding(0)
            .style(|_, _| Default::default())
            .on_press(Message::Library(Change::Mark(job.id)));
        container(mark).padding(space::S)
    };
    let solid = special.map(|symbol| {
        let mark = container(badge(symbol, color::TEXT));
        mark.align_bottom(Fill).padding(space::S)
    });
    let content = stack![tile, solid, heart];
    if several && selected {
        stack![content, mark(true)].into()
    } else {
        hover(content, mark(selected))
    }
}

fn details<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    if let Some(item) = Item::of(job) {
        return material::view(state, job, item);
    }
    let Some(made) = Made::of(job) else { return asset::view(state, job) };
    let (width, height) = made.size();
    let path = state.output(job);
    let picture = path.as_deref().and_then(|path| state.images.best(path));
    let missing = path.as_deref().is_some_and(|path| state.images.failed(path));
    let inner = PANEL_WIDTH - 2.0 * space::L;
    let shown = (inner * height as f32 / width as f32).clamp(120.0, 300.0);
    let picture: Element<_> = match picture {
        Some(picture) => iced::widget::image(&picture.handle)
            .width(Fill)
            .height(shown)
            .content_fit(iced::ContentFit::Contain)
            .into(),
        None => {
            let symbol = if missing { Icon::ImageOff } else { Icon::Image };
            container(cover(None, symbol)).height(shown).into()
        }
    };
    let missing = missing.then(|| caption("The file was moved or deleted outside localpipe."));

    let copy = Some(Message::Copy(made.prompt().to_owned()));
    let prompt = column![
        row![label("Prompt"), gap(), icon_button(Kind::Ghost, Icon::Copy, "Copy the prompt", copy)]
            .align_y(Alignment::Center),
        body(made.prompt()).line_height(1.45).wrapping(text::Wrapping::WordOrGlyph),
    ];
    let preset = job.spec.preset.as_deref().and_then(|id| state.known().preset(id));
    let loras: Vec<String> = job
        .spec
        .loras
        .iter()
        .map(|used| {
            let addon = state.known().addon(lp_core::AddonKind::Lora, &used.file);
            let name = addon.map_or(used.file.as_str(), |addon| &addon.name);
            format!("{name} at {:.2}", used.strength)
        })
        .collect();
    let steps = if made.task == Task::Upscale { None } else { made.steps() };
    let base = made.base();
    let facts = [
        Some(fact("Model", state.base_name(&base).to_owned())),
        preset.map(|preset| fact("Preset", preset.name.clone())),
        (!loras.is_empty()).then(|| fact("LoRAs", loras.join("\n"))),
        Some(fact("Size", format!("{width} × {height}"))),
        Some(fact("Seed", made.seed().to_string())),
        steps.map(|steps| fact("Steps", steps.to_string())),
    ];
    let facts = column(facts.into_iter().flatten())
        .extend(origin_facts(job).map(|(name, value)| fact(name, value)))
        .spacing(space::S);
    let content = column![
        picture,
        missing,
        actions::panel(state, job),
        prompt.spacing(2),
        facts,
        origin(state, &made)
    ];
    scroll(container(content.spacing(space::L)).padding(space::L)).height(Fill).into()
}

/// When it was made, and for which agent if the user did not make it.
fn origin_facts(job: &Job) -> impl Iterator<Item = (&'static str, String)> {
    let agent = job.spec.agent.as_ref().map(|agent| ("Made for", format::plain(agent, 40)));
    let made = ("Made", format::date(job.finished_at.unwrap_or(job.created_at)));
    [Some(made), agent].into_iter().flatten()
}

fn fact<'a>(name: &'static str, value: String) -> Element<'a, Message> {
    let value = body(value).size(size::LABEL).wrapping(text::Wrapping::WordOrGlyph);
    row![caption(name).width(84), value.width(Fill)].spacing(space::S).into()
}

/// "1 item"
fn items(count: usize) -> String {
    if count == 1 { "1 item".into() } else { format!("{count} items") }
}

/// The pictures it was made from.
fn origin<'a>(state: &'a State, made: &Made<'a>) -> Option<Element<'a, Message>> {
    let sources = made.sources();
    if sources.is_empty() {
        return None;
    }
    let sources = sources.into_iter().map(|path| {
        let maker: Option<JobId> = state.jobs.maker(std::path::Path::new(path)).map(|job| job.id);
        match maker {
            Some(id) => chip("Show the source image", Some(Message::Locate(id))),
            None => caption("An imported picture").into(),
        }
    });
    let what = if made.task == Task::Upscale { "Enlarged from" } else { "Made from" };
    Some(column![label(what)].extend(sources).spacing(space::S).into())
}

/// Several images or models are selected.
fn selection(state: &State) -> Element<'_, Message> {
    let selected = &state.library.selected;
    let all_favourites =
        selected.iter().filter_map(|id| state.jobs.get(*id)).all(|job| job.favourite);
    let (name, favourite) = if all_favourites {
        ("Remove from favourites", false)
    } else {
        ("Add to favourites", true)
    };
    let favourite = Some(Message::FavouriteSelected(favourite));
    let clear = Some(Message::Library(Change::ClearSelection));
    let all = Some(Message::Library(Change::SelectAll));
    let usable = state.usable_for_training(selected);
    let lora = (!usable.is_empty()).then(|| {
        action(Kind::Secondary, "Use for a LoRA", Some(Message::UseForTraining(usable)))
            .icon(Icon::GraduationCap)
            .wide()
    });
    let content = column![
        subtitle(format!("{} selected", items(selected.len()))),
        soft("Hold Ctrl or Shift while you click to select more."),
        action(Kind::Secondary, name, favourite).icon(Icon::Heart).wide(),
        lora,
        action(Kind::Secondary, "Select all", all).icon(Icon::CheckCheck).wide(),
        action(Kind::Secondary, "Clear selection", clear).icon(Icon::X).wide(),
        action(Kind::Danger, "Delete", Some(Message::DeleteSelected)).icon(Icon::Trash2).wide(),
    ];
    container(content.spacing(space::M)).padding(space::L).into()
}

/// What the question before deleting images and models says.
pub fn delete_question(state: &State, jobs: &[JobId]) -> (String, String) {
    let favourites =
        jobs.iter().filter_map(|id| state.jobs.get(*id)).filter(|job| job.favourite).count();
    let known = || jobs.iter().filter_map(|id| state.jobs.get(*id));
    let heading = match jobs {
        [only] => {
            let job = state.jobs.get(*only);
            let what = match job.and_then(Item::of).map(|item| item.kind) {
                Some(Kinds::Texture) => "this texture",
                Some(Kinds::Maps) => "these maps",
                Some(Kinds::Material) => "this material",
                Some(Kinds::Pieces) => "these building pieces",
                None if job.is_some_and(is_model) => "this 3D model",
                None => "this image",
            };
            format!("Delete {what}?")
        }
        _ if known().all(|job| special_symbol(job).is_none()) => {
            format!("Delete {} images?", jobs.len())
        }
        _ => format!("Delete {} items?", jobs.len()),
    };
    let files = known().map(|job| job.outputs.len()).sum::<usize>();
    let files = if files == 1 { "The file is" } else { "The files are" };
    let mut text = format!("{files} deleted from your disk for good. This cannot be undone.");
    if known().flat_map(|job| state.dependants(job)).any(|other| !jobs.contains(&other.id)) {
        text.push_str(
            "\n\nSomething else was made from it. That is kept, but you cannot make it again with \
             other settings.",
        );
    }
    match favourites {
        0 => {}
        1 if jobs.len() == 1 => text.push_str("\n\nIt is one of your favourites."),
        1 => text.push_str("\n\nOne of them is a favourite."),
        count => text.push_str(&format!("\n\n{count} of them are favourites.")),
    }
    (heading, text)
}
