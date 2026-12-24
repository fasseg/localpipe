//! Questions and details on top of the page.

use iced::advanced::widget::Id;
use iced::widget::{column, container, opaque, row, text::Wrapping};
use iced::{Alignment, Element, Fill, Length};
use lp_core::JobId;
use lp_core::api::EngineState;
use lucide_icons::Icon;

use super::{download, library, training};
use crate::format;
use crate::state::{Dialog, Message, State, can_download};
use crate::theme::{self, color, space};
use crate::widgets::{Kind, action, body, icon, log, message, soft, spinner, subtitle};

/// Gets keyboard focus when a dialog opens.
pub const SAFE_CHOICE: Id = Id::new("safe choice");

fn over<'a>(content: impl Into<Element<'a, Message>>, width: f32) -> Element<'a, Message> {
    let card = container(content).padding(space::XL).width(width).style(theme::floating);
    opaque(container(card).center(Fill).style(theme::fill(color::SCRIM)))
}

pub fn view<'a>(state: &'a State, dialog: &'a Dialog) -> Element<'a, Message> {
    match dialog {
        Dialog::DeleteModel(id) => {
            let model = state.model(id);
            let name = model.map_or(id.as_str(), |model| &model.name);
            let size = format::bytes(model.map_or(0, |model| model.total_size()));
            let mut text = format!(
                "This frees up to {size}. Files that another installed model uses are kept. You \
                 can download it again at any time."
            );
            if state.first_models().contains(id) {
                text.push_str("\n\nWithout it, Create cannot make images.");
            }
            question(format!("Delete {name}?"), text, "Keep it", Kind::Danger, "Delete")
        }
        Dialog::DeleteResults(jobs) => {
            let (heading, text) = library::delete_question(state, jobs);
            question(heading, text, "Keep", Kind::Danger, "Delete for good")
        }
        Dialog::DeleteAddon(id) => {
            let name = state.addons.find(id).map_or(id.file.as_str(), |addon| &addon.name);
            let text = "The file is deleted from your disk. Images you made with it are kept, but \
                        you cannot make them again without it.";
            let heading = format!("Delete {}?", format::plain(name, 60));
            question(heading, text.into(), "Keep it", Kind::Danger, "Delete")
        }
        Dialog::DeleteTraining(id) => {
            let name = state.training.get(*id).map_or("this LoRA", |training| &training.name);
            let is_busy = state.newest_run(*id).is_some_and(|run| !run.status.is_finished());
            let stops = if is_busy { "It is being trained. That stops.\n\n" } else { "" };
            let text = format!(
                "{stops}The descriptions, all versions and the test pictures are deleted for \
                 good. LoRAs that you have kept stay, and so do the pictures that you have chosen \
                 from your disk or the library."
            );
            let heading = format!("Delete the training of {}?", format::plain(name, 60));
            question(heading, text, "Keep it", Kind::Danger, "Delete for good")
        }
        Dialog::DescribeAgain => question(
            "Write all descriptions again?".into(),
            "New ones replace all that are there now, also those that you wrote or changed \
             yourself."
                .into(),
            "Keep them",
            Kind::Primary,
            "Write again",
        ),
        Dialog::ForTraining(jobs) => for_training(state, jobs),
        Dialog::RemoveHost(host) => question(
            format!("Remove {host}?"),
            "Its key is deleted too. Everything you downloaded from there is kept.".into(),
            "Keep it",
            Kind::Danger,
            "Remove",
        ),
        Dialog::NeedsModels(workflow) => needs_models(state, workflow),
        Dialog::StopEngine => question(
            "Stop the engine?".into(),
            interrupts(
                state,
                "Something is being made right now. It is lost if you stop. Waiting jobs stay in \
                 the queue.",
            ),
            "Keep running",
            Kind::Danger,
            "Stop engine",
        ),
        Dialog::RestartEngine => question(
            "Restart the engine?".into(),
            interrupts(
                state,
                "Something is being made right now. It is lost if you restart. Waiting jobs \
                 continue afterwards.",
            ),
            "Not now",
            Kind::Danger,
            "Restart engine",
        ),
        Dialog::ReplaceExport(folder) => question(
            "Replace the earlier export?".into(),
            format!(
                "There is already an export in {}. Files with the same name are replaced, others \
                 in the folder stay.",
                folder.display()
            ),
            "Keep it",
            Kind::Primary,
            "Replace",
        ),
        Dialog::RunSetup => question(
            "Run the setup now?".into(),
            interrupts(
                state,
                "It has to stop the engine, and something is being made right now. That is lost \
                 if you continue. Waiting jobs stay in the queue.",
            ),
            "Not now",
            Kind::Danger,
            "Run the setup",
        ),
        Dialog::EngineFailure => engine_failure(state),
    }
}

/// What stopping the engine does to the job it works on. `text` is for all but a training.
fn interrupts(state: &State, text: &str) -> String {
    let training = "A training is running right now. It is paused if you continue, and \"Go on\" \
                    starts it again from the last saved state.";
    if state.running_training().is_some() { training.into() } else { text.into() }
}

fn question<'a>(
    heading: String,
    text: String,
    no: &'a str,
    kind: Kind,
    yes: &'a str,
) -> Element<'a, Message> {
    let content = column![
        subtitle(heading),
        // Paths have no spaces to break a line at.
        body(text).color(color::TEXT_SOFT).line_height(1.45).wrapping(Wrapping::WordOrGlyph),
        buttons(no, kind, yes),
    ];
    over(content.spacing(space::L), 440.0)
}

/// Every choice is a button of its own.
fn for_training<'a>(state: &'a State, jobs: &'a [JobId]) -> Element<'a, Message> {
    let heading = match jobs.len() {
        1 => "Which LoRA is this picture for?".into(),
        count => format!("Which LoRA are these {count} pictures for?"),
    };
    let close = action(Kind::Secondary, "Cancel", Some(Message::CloseDialog)).id(SAFE_CHOICE);
    let content = column![
        subtitle(heading),
        soft("They are copied. You can delete the originals later."),
        training::choose(state, jobs),
        container(close).align_right(Fill),
    ];
    over(content.spacing(space::L), 440.0)
}

fn buttons<'a>(no: &'a str, kind: Kind, yes: &'a str) -> Element<'a, Message> {
    let buttons = row![
        action(Kind::Secondary, no, Some(Message::CloseDialog)).id(SAFE_CHOICE),
        action(kind, yes, Some(Message::Confirm)),
    ];
    container(buttons.spacing(space::S)).align_right(Fill).into()
}

/// Something was asked for that needs more models.
fn needs_models<'a>(state: &'a State, workflow: &str) -> Element<'a, Message> {
    let missing = state.missing(state.templates.models(workflow));
    let missing: Vec<_> =
        missing.filter_map(|(id, current)| Some((state.model(id)?, current))).collect();
    if missing.is_empty() {
        let close = action(Kind::Primary, "Close", Some(Message::CloseDialog)).id(SAFE_CHOICE);
        let text = body("Everything is installed now. You can try it again.");
        let content = column![subtitle("Ready"), text, container(close).align_right(Fill)];
        return over(content.spacing(space::L), 440.0);
    }
    let total = format::bytes(missing.iter().map(|(model, _)| model.total_size()).sum());
    let models = missing.iter().map(|(model, current)| {
        let text = column![body(&model.name), soft(&model.purpose)].spacing(2);
        let size = soft(format::bytes(model.total_size()));
        let header = row![text.width(Fill), size].spacing(space::M);
        let status = download::status(current);
        let login = download::login(state, model);
        column![header.align_y(Alignment::Center), status, login].spacing(space::S).into()
    });
    let can_start = missing.iter().any(|(model, now)| can_download(now) && !state.lacks_key(model));
    let no = if can_start { "Not now" } else { "Close" };
    let yes = can_start.then(|| {
        let label = format!("Download {total}");
        action(Kind::Primary, label, Some(Message::Confirm)).icon(Icon::Download)
    });
    let no = action(Kind::Secondary, no, Some(Message::CloseDialog)).id(SAFE_CHOICE);
    let models = container(column(models).spacing(space::L)).padding(space::L);
    let content = column![
        subtitle("This needs one more download"),
        soft("It is downloaded once and then runs on this computer."),
        models.width(Fill).style(theme::well),
        container(row![no, yes].spacing(space::S)).align_right(Fill),
    ];
    over(content.spacing(space::L), 480.0)
}

fn engine_failure(state: &State) -> Element<'_, Message> {
    // The engine can recover while the dialog is open.
    let EngineState::Failed { message, log_tail } = &state.engine else {
        let close = action(Kind::Secondary, "Close", Some(Message::CloseDialog)).id(SAFE_CHOICE);
        let content =
            column![subtitle("The engine is running again"), container(close).align_right(Fill)];
        return over(content.spacing(space::L), 440.0);
    };
    let copy = Message::Copy(format!("{message}\n\n{log_tail}"));
    let content = column![
        row![
            icon(Icon::CircleAlert, 20.0).color(color::DANGER),
            subtitle("The engine could not keep running")
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
        body(message).color(color::TEXT_SOFT).line_height(1.45),
        log(log_tail, Length::Shrink, copy),
        buttons("Close", Kind::Primary, "Start again"),
    ];
    over(content.spacing(space::L), 640.0)
}

pub fn closing<'a>() -> Element<'a, Message> {
    let content = message(
        spinner(28.0, color::TEXT_SOFT),
        "Closing…",
        "Stopping the engine and freeing the graphics card.",
    )
    .push(action(Kind::Ghost, "Close now", Some(Message::CloseNow)));
    over(container(content.spacing(space::M)).center_x(Fill), 360.0)
}
