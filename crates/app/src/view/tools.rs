//! What to do if the tools for 3D models and materials are not installed.

use iced::widget::{column, container};
use iced::{Element, Fill};
use lp_core::api::{Command, SetupState};
use lucide_icons::Icon;

use crate::state::{Message, State};
use crate::theme::{self, space};
use crate::widgets::{Kind, action, body, busy_bar, caption, soft};

pub fn missing(state: &State) -> Element<'_, Message> {
    let run =
        |label| action(Kind::Primary, label, Some(Message::RunSetup)).icon(Icon::Download).wide();
    let content = match &state.setup {
        SetupState::Idle => column![
            body("The tools for this step are missing"),
            soft(
                "The setup installs them into the folder of localpipe. What is there already is \
                 not downloaded again."
            ),
            run("Run the setup again"),
        ],
        SetupState::Running { step } => column![
            body("Installing the tools"),
            busy_bar(),
            caption(step),
            action(Kind::Secondary, "Cancel", Some(Message::Send(Command::CancelSetup)))
                .wide()
                .height(32.0),
        ],
        SetupState::Failed { message } => {
            column![body("The tools could not be installed"), soft(message), run("Try again")]
        }
    };
    container(content.spacing(space::S)).padding(space::M).width(Fill).style(theme::hint).into()
}
