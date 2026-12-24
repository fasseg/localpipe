//! Step 4: what every version of the LoRA has learned, and which one is kept.

use iced::widget::{Space, column, container, responsive, row, stack};
use iced::{Alignment, Element, Fill, Theme, border};
use lp_core::training::Stage as Version;
use lp_core::{Job, JobId, JobStatus};
use lucide_icons::Icon;

use super::edit;
use crate::format;
use crate::state::images::Quality;
use crate::state::training::{
    MOST_PROMPTS, Message as Edit, Open, Row, prompt_of, test_size, trained_with, version_name,
};
use crate::state::{List, Menu, Message, State};
use crate::theme::{self, color, radius, size, space};
use crate::view::create::canvas::{bar_below, preview};
use crate::view::{dropdown, line, list_id, zoom_controls};
use crate::widgets::focus::Focus;
use crate::widgets::stage::{Content, Stage};
use crate::widgets::{
    Kind, action, body, caption, cover, disclosure, elide, field, gap, icon, icon_button, label,
    note, scroll, soft, spinner, tile, tip_above,
};

/// Large enough to recognise a face.
const NARROWEST: f32 = 100.0;
const WIDEST: f32 = 300.0;

pub fn view<'a>(state: &'a State, open: &'a Open) -> Element<'a, Message> {
    let versions = state.compared_stages();
    let last = versions.last().copied();
    let lines = versions.into_iter().rev().map(|version| one_version(state, open, version, last));
    let versions = column![label("Versions")].extend(lines).spacing(space::XS);
    let missing = state.missing_tests().len();
    // With other prompts, the button is below them.
    let missing = (missing > 0 && !open.prompts_open).then(|| {
        let text = match missing {
            1 => "Make 1 missing picture".into(),
            count => format!("Make {count} missing pictures"),
        };
        let make = action(Kind::Secondary, text, Some(edit(Edit::Test)));
        make.icon(Icon::WandSparkles).wide().height(32.0)
    });
    let advice = "The last one is usually the best. If its pictures look stiff or all the same, \
                  take an earlier one.";
    let toggle = edit(Edit::TogglePrompts);
    column![
        runs(state),
        versions,
        note(Icon::Info, color::TEXT_SOFT, advice),
        missing,
        disclosure("Try something else", open.prompts_open, toggle),
        open.prompts_open.then(|| prompts(state, open)),
    ]
    .spacing(space::L)
    .into()
}

/// The choice between several runs.
fn runs(state: &State) -> Option<Element<'_, Message>> {
    let runs = state.runs_to_compare();
    let current = state.compared_run().filter(|_| runs.len() > 1)?;
    let name = |id: JobId| {
        let Some(job) = state.jobs.get(id) else { return "Earlier training".to_owned() };
        let settings = trained_with(job);
        format!("{}, {} steps", format::date(job.created_at), settings.steps)
    };
    let choices = dropdown(state, Menu::TrainingRun, name(current), 300.0, || {
        runs.iter().map(|id| (name(*id), *id == current, edit(Edit::Run(*id)))).collect()
    });
    Some(column![label("Training"), choices].spacing(space::S).into())
}

fn one_version<'a>(
    state: &'a State,
    open: &Open,
    version: Version,
    last: Option<Version>,
) -> Element<'a, Message> {
    let is_kept = state.kept_file(version).is_some();
    let shown = open.large.and_then(|id| state.version_of(state.jobs.get(id)?)) == Some(version);
    let shade = if shown { color::ACCENT } else { color::TEXT };
    let name = body(version_name(Some(version))).color(shade);
    let end = (last == Some(version)).then(|| caption("the last"));
    let button = if is_kept {
        action(Kind::Secondary, "Use it", Some(edit(Edit::Use(version)))).icon(Icon::Check)
    } else {
        let free = open.keeping.is_none();
        action(Kind::Ghost, "Keep", free.then_some(edit(Edit::Keep(version))))
    };
    let busy = (open.keeping == Some(version)).then(|| spinner(14.0, color::TEXT_SOFT));
    row![name, end, gap(), busy, button.height(28.0)]
        .spacing(space::S)
        .align_y(Alignment::Center)
        .into()
}

/// What the test pictures show.
fn prompts<'a>(state: &'a State, open: &'a Open) -> Element<'a, Message> {
    let prompts = open.prompts();
    let count = prompts.len();
    let lines = prompts.iter().enumerate().map(|(index, prompt)| {
        let text =
            field("What should it show?", prompt, move |text| edit(Edit::Prompt(index, text)));
        let remove = (count > 1).then_some(edit(Edit::RemovePrompt(index)));
        row![text, icon_button(Kind::Ghost, Icon::X, "Leave this one out", remove)]
            .spacing(space::XS)
            .align_y(Alignment::Center)
            .into()
    });
    let trigger = open.now.trigger.trim().to_lowercase();
    let lacks_it = prompts.iter().any(|prompt| !prompt.to_lowercase().contains(&trigger));
    let lacks_it = lacks_it.then(|| {
        let text = "Without the trigger word, a picture hardly shows what was learned.";
        note(Icon::TriangleAlert, color::TEXT, text)
    });
    let missing = state.missing_tests().len();
    let make = match missing {
        0 => "All of them are made".into(),
        1 => "Make 1 picture".into(),
        count => format!("Make {count} pictures"),
    };
    let make = action(Kind::Secondary, make, (missing > 0).then_some(edit(Edit::Test)));
    let add = (count < MOST_PROMPTS).then(|| {
        action(Kind::Ghost, "Add one", Some(edit(Edit::AddPrompt))).icon(Icon::Plus).height(28.0)
    });
    let usual = (!open.now.prompts.is_empty()).then(|| {
        action(Kind::Ghost, "The usual ones", Some(edit(Edit::UsualPrompts))).height(28.0)
    });
    column![
        caption("Each line is one picture for every version. Earlier pictures stay."),
        column(lines).spacing(space::S),
        row![add, usual].spacing(space::S),
        lacks_it,
        make.icon(Icon::WandSparkles).wide().height(32.0),
    ]
    .spacing(space::M)
    .into()
}

// --- The stage ---

pub fn stage<'a>(state: &'a State, open: &'a Open) -> Element<'a, Message> {
    let large = open.large.and_then(|id| state.jobs.get(id));
    let content = match large {
        Some(job) => alone(state, job),
        None => all(state),
    };
    container(content).width(Fill).height(Fill).style(theme::fill(color::CANVAS)).into()
}

fn all(state: &State) -> Element<'_, Message> {
    let versions = state.versions();
    let rows = state.test_rows();
    let cells: Vec<Vec<Option<&Job>>> =
        rows.iter().map(|row| state.test_cells(row, &versions)).collect();
    let all = || cells.iter().flatten().flatten();
    let total = cells.iter().map(Vec::len).sum::<usize>();
    let done = all().filter(|job| job.status == JobStatus::Succeeded).count();
    let is_busy = all().any(|job| !job.status.is_finished());
    let heading = if is_busy {
        format!("{done} of {total} test pictures are ready. The last version comes first.")
    } else {
        "The same picture with every version. Click one to see it large.".into()
    };
    let busy = is_busy.then(|| spinner(size::ICON, color::TEXT_SOFT));
    let heading = row![busy, soft(heading)].spacing(space::S).align_y(Alignment::Center);
    let grid = responsive(move |area| {
        let gap = space::S;
        let inner = area.width - 2.0 * space::L;
        // One line for each prompt, unless the window is too narrow for that.
        let fitting = (((inner + gap) / (NARROWEST + gap)) as usize).max(1);
        let columns = versions.len().min(fitting);
        let side = ((inner - gap * (columns - 1) as f32) / columns as f32).floor().min(WIDEST);
        let blocks = rows.iter().zip(&cells).map(|(line, jobs)| {
            let cells: Vec<_> = versions.iter().copied().zip(jobs.iter().copied()).collect();
            let lines = cells.chunks(columns).map(|cells| {
                let cells = cells.iter().map(|(version, job)| cell(state, *version, *job, side));
                row(cells).spacing(gap).into()
            });
            column![prompt(line), column(lines).spacing(space::M)].spacing(space::S).into()
        });
        let blocks = container(column(blocks).spacing(space::XL)).padding([0.0, space::L]);
        let blocks = column![blocks, Space::new().height(space::L)];
        scroll(blocks).id(list_id(List::TrainingPictures)).height(Fill).into()
    });
    column![container(heading).center_y(52).padding([0.0, space::L]), grid].into()
}

fn prompt<'a>(line: &Row<'_>) -> Element<'a, Message> {
    elide(line.prompt.to_string(), size::BODY, color::TEXT).into()
}

fn cell<'a>(
    state: &'a State,
    version: Option<Version>,
    job: Option<&'a Job>,
    side: f32,
) -> Element<'a, Message> {
    let frame = |content: Element<'a, Message>| -> Element<'a, Message> {
        let frame = container(content).center(Fill).style(|_: &Theme| {
            container::Style::default().background(color::PANEL).border(border::rounded(radius::S))
        });
        frame.into()
    };
    let symbol = |symbol, help: &'static str| {
        tip_above(frame(icon(symbol, 18.0).color(color::TEXT_DISABLED).into()), help)
    };
    let content = match job {
        None => symbol(Icon::ImageOff, "This picture was not made"),
        Some(job) => match job.status {
            JobStatus::Queued => symbol(Icon::Clock, "This picture waits for the others"),
            JobStatus::Running => match preview(state, job) {
                Some(picture) => stack![
                    cover(Some(picture), Icon::Image),
                    container(spinner(18.0, color::TEXT)).align_right(Fill).padding(space::S)
                ]
                .into(),
                None => frame(spinner(20.0, color::TEXT_SOFT)),
            },
            JobStatus::Succeeded => {
                let path = state.output(job);
                let picture = path.and_then(|path| state.images.ready(&path, Quality::Thumbnail));
                let picture = picture.or_else(|| preview(state, job));
                let open = edit(Edit::Large(Some(job.id)));
                let tile =
                    tile(container(cover(picture, Icon::Image)).padding(2), false, open.clone());
                let tile = tile.width(Fill).height(Fill);
                tip_above(Focus::press(tile, Some(open)), "See it large")
            }
            JobStatus::Failed | JobStatus::Cancelled | JobStatus::Interrupted => {
                let again = edit(Edit::GoOn(job.id));
                let content = container(icon(Icon::RotateCcw, 18.0)).center(Fill);
                let tile = tile(content, false, again.clone()).width(Fill).height(Fill);
                tip_above(Focus::press(tile, Some(again)), "It was not finished. Try it again")
            }
        },
    };
    let is_kept = version.is_some_and(|version| state.kept_file(version).is_some());
    let kept = is_kept.then(|| icon(Icon::Check, 12.0).color(color::ACCENT));
    let name = match version {
        Some(version) => format!("{} steps", version.step),
        None => "Without".into(),
    };
    let name = row![caption(name), kept].spacing(space::XS).align_y(Alignment::Center);
    column![container(content).width(side).height(side), name].spacing(space::XS).width(side).into()
}

/// One test picture, as large as possible.
fn alone<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    let path = state.output(job);
    let picture = path.as_deref().and_then(|path| state.images.best(path));
    let failed = path.as_deref().is_none_or(|path| state.images.failed(path));
    let content: Element<_> = match picture {
        Some(picture) => {
            let content = Content::One(picture);
            Stage::new(content, test_size(job), state.zoom, Message::Zoom).into()
        }
        None if failed => {
            container(soft("The picture cannot be opened. Its file is missing or damaged."))
                .center(Fill)
                .into()
        }
        None => container(spinner(28.0, color::TEXT_SOFT)).center(Fill).into(),
    };
    let content = container(content).padding(space::L).width(Fill).height(Fill);
    let zoom = zoom_controls(state.zoom, Message::ZoomStep, Message::ZoomFit);
    let zoom =
        container(container(zoom).style(theme::floating)).align_right(Fill).padding(space::M);
    let back = action(Kind::Secondary, "All pictures", Some(edit(Edit::Large(None))));
    let compare = action(Kind::Secondary, "Compare", Some(edit(Edit::Compare(job.id))));
    let text = column![
        body(version_name(state.version_of(job))),
        elide(prompt_of(job), size::CAPTION, color::TEXT_MUTED),
    ];
    let bar = row![
        text.spacing(space::XS).width(Fill),
        back.icon(Icon::LayoutGrid).height(32.0),
        compare.icon(Icon::Columns2).height(32.0),
    ];
    let bar = bar_below(bar.spacing(space::S).align_y(Alignment::Center).into());
    column![stack![content, zoom], line(), bar].into()
}
