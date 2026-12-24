//! Step 2: what the LoRA is about, and what every picture shows.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{Space, column, container, row, text_editor};
use iced::{Alignment, Element, Fill};
use lp_core::Job;
use lp_core::api::Command;
use lp_core::training::{Subject, TrainingPicture};
use lucide_icons::Icon;

use super::{edit, pictures};
use crate::state::training::{Message as Edit, Open};
use crate::state::{Dialog, List, Message, State};
use crate::theme::{self, color, size, space};
use crate::view::steps::{self, choices};
use crate::view::{line, list_id};
use crate::widgets::{Kind, action, caption, cover, field, icon, label, note, scroll, soft};

const HEIGHT: f32 = 92.0;

pub fn view<'a>(state: &'a State, open: &'a Open) -> Element<'a, Message> {
    let subject = open.now.subject;
    let subjects = Subject::ALL.map(|kind| {
        let name = match kind {
            Subject::Character => "Character",
            Subject::Object => "Object",
            Subject::Style => "Style",
        };
        (name, subject == kind, edit(Edit::Subject(kind)))
    });
    let about = match subject {
        Subject::Character => "One person, animal or figure that you want to see in new pictures.",
        Subject::Object => "One thing, such as a vehicle, a weapon or a piece of furniture.",
        Subject::Style => "How pictures are drawn or painted, whatever they show.",
    };
    let subjects = column![label("What is it?"), choices(subjects, 3, 34.0), caption(about)];

    let trigger = field("For example: jaxel", &open.now.trigger, |word| edit(Edit::Trigger(word)));
    let trigger = column![
        label("Trigger word"),
        trigger,
        caption(
            "A made-up word that switches the LoRA on. The app adds it to every text, and later \
             you write it into your prompts."
        ),
    ];

    let has_empty = open.now.pictures.iter().any(|picture| picture.text.trim().is_empty());
    let is_free = state.describing(open.now.id).is_none();
    let again = (!has_empty && is_free).then(|| {
        let ask = Some(Message::Open(Dialog::DescribeAgain));
        action(Kind::Secondary, "Write all again", ask).icon(Icon::RotateCcw).wide().height(32.0)
    });
    let failed = state.describing_failed(open.now.id).filter(|_| has_empty).map(problem);
    column![
        subjects.spacing(space::S),
        trigger.spacing(space::S),
        note(Icon::Info, color::TEXT_SOFT, advice(subject)),
        failed,
        again,
    ]
    .spacing(space::L)
    .into()
}

fn advice(subject: Subject) -> &'static str {
    match subject {
        Subject::Character => {
            "Describe what may change: pose, place, light, clothes. Leave out what should stay \
             the same, such as face and hair, or clothes that belong to the character. The \
             trigger word stands for that."
        }
        Subject::Object => {
            "Describe what changes: place, light, view. Leave out what the object looks like. The \
             trigger word stands for that."
        }
        Subject::Style => {
            "Describe what can be seen, but not how it is drawn or painted. The trigger word \
             stands for that."
        }
    }
}

fn problem(job: &Job) -> Element<'_, Message> {
    let text = job.error.as_ref().map_or("They were not finished.", |error| &error.message);
    note(Icon::CircleAlert, color::DANGER, text)
}

pub fn stage<'a>(state: &'a State, open: &'a Open) -> Element<'a, Message> {
    let trigger = open.now.trigger.trim();
    let heading = if trigger.is_empty() {
        "What can be seen in each picture? Short sentences are enough.".into()
    } else {
        format!("What can be seen in each picture? \"{trigger}\" is added to every text.")
    };
    let subject = open.now.subject;
    let lines = open.now.pictures.iter().map(|picture| entry(state, open, picture, subject));
    let lines = container(column(lines).spacing(space::M)).padding([0.0, space::L]);
    let lines = column![lines, Space::new().height(space::L)];
    let lines = scroll(lines).id(list_id(List::TrainingPictures)).height(Fill);
    let heading = container(soft(heading)).center_y(52).padding([0.0, space::L]);
    let writing = state.describing(open.now.id).map(|job| {
        let cancel = Message::Send(Command::Cancel(job.id));
        column![line(), steps::progress(state, job, cancel)]
    });
    let content = column![heading, lines, writing];
    container(content).width(Fill).height(Fill).style(theme::fill(color::CANVAS)).into()
}

fn entry<'a>(
    state: &'a State,
    open: &'a Open,
    picture: &'a TrainingPicture,
    subject: Subject,
) -> Element<'a, Message> {
    let (shown, symbol) = pictures::thumbnail(state, &picture.file);
    let shown = container(cover(shown, symbol)).width(HEIGHT).height(HEIGHT);
    let Some(content) = open.texts.get(&picture.file) else { return shown.into() };
    let placeholder = match subject {
        Subject::Character => "For example: sitting on a bench in a park, seen from the side",
        Subject::Object => "For example: on a wooden table by a window, seen from above",
        Subject::Style => "For example: small boats in a harbour in the evening",
    };
    let file = &picture.file;
    let editor = text_editor(content)
        .placeholder(placeholder)
        .on_action(|action| edit(Edit::Text(file.clone(), action)))
        .key_binding(|press| {
            let enter = press.key == Key::Named(Named::Enter);
            if enter && press.modifiers == Modifiers::CTRL {
                Some(text_editor::Binding::Custom(Message::Generate))
            } else {
                text_editor::Binding::from_key_press(press)
            }
        })
        .size(size::BODY)
        .line_height(1.4)
        .padding(space::M)
        .height(HEIGHT)
        .style(theme::editor);
    let empty = picture.text.trim().is_empty();
    let mark = icon(Icon::Check, size::ICON);
    let mark = mark.color(if empty { iced::Color::TRANSPARENT } else { color::TEXT_MUTED });
    row![shown, editor, mark].spacing(space::M).align_y(Alignment::Center).into()
}
