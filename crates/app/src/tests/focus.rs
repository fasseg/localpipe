//! Tab moves through the controls and Enter presses the one that has focus.

use iced::advanced::renderer::Headless;
use iced::advanced::widget::operation::{self, Operation, Outcome};
use iced::advanced::{clipboard, mouse, renderer};
use iced::keyboard::key::Named;
use iced::time::Instant;
use iced::{Event, Renderer, Size, window};
use iced_runtime::UserInterface;
use iced_runtime::user_interface::Cache;
use iced_test::simulator::press_key;

use super::*;
use crate::state::Dialog;

/// Focuses the control number `tabs` with Tab, then presses `key`. Returns what this sends and the
/// picture at twice the size.
pub fn press_focused(
    ui: &Ui,
    size: Size,
    tabs: usize,
    key: Option<Named>,
) -> (Vec<Message>, Vec<u8>) {
    // Loads the fonts and selects the software renderer.
    drop(ui.simulator(size));
    let settings = crate::settings();
    let new = <Renderer as Headless>::new(
        settings.default_font,
        settings.default_text_size,
        Some("tiny-skia"),
    );
    let mut renderer = iced_test::futures::futures::executor::block_on(new).unwrap();
    let mut interface =
        UserInterface::build(view::root(&ui.state), size, Cache::default(), &mut renderer);
    for _ in 0..tabs {
        let mut step: Box<dyn Operation> = Box::new(operation::focusable::focus_next());
        loop {
            interface.operate(&renderer, step.as_mut());
            match step.finish() {
                Outcome::Chain(next) => step = next,
                _ => break,
            }
        }
    }
    let mut messages = Vec::new();
    // Controls find out in a redraw whether they are enabled.
    let redraw = Event::Window(window::Event::RedrawRequested(Instant::now()));
    let events: Vec<_> = key.map(|key| press_key(key, None)).into_iter().chain([redraw]).collect();
    let cursor = mouse::Cursor::Unavailable;
    let _ = interface.update(&events, cursor, &mut renderer, &mut clipboard::Null, &mut messages);
    let style = renderer::Style { text_color: crate::theme::color::TEXT };
    interface.draw(&mut renderer, &crate::theme::theme(), &style, cursor);
    let pixels = Size::new(size.width as u32 * 2, size.height as u32 * 2);
    let picture = renderer.screenshot(pixels, 2.0, crate::theme::color::WINDOW);
    (messages, picture)
}

pub fn reached(ui: &Ui, key: Named) -> Vec<Message> {
    (1..60).flat_map(|tabs| press_focused(ui, WINDOW, tabs, Some(key)).0).collect()
}

#[test]
fn every_part_of_create_can_be_reached_and_pressed_with_the_keyboard() {
    let mut ui = Ui::ready(vec![]);
    ui.write_prompt("a fox");
    let sent = reached(&ui, Named::Enter);
    let has = |test: fn(&Message) -> bool| sent.iter().any(test);
    use crate::state::{Page, create::Message as Edit};
    assert!(has(|m| matches!(m, Message::Generate)));
    assert!(has(|m| matches!(m, Message::Go(Page::Models))));
    assert!(has(|m| matches!(m, Message::ToggleQueue)));
    assert!(has(|m| matches!(m, Message::Create(Edit::Size(1360, 768)))));
    assert!(has(|m| matches!(m, Message::Create(Edit::RollSeed))));
}

#[test]
fn the_page_below_a_dialog_cannot_be_reached() {
    let mut ui = Ui::ready(vec![]);
    ui.write_prompt("a fox");
    ui.send(Message::Open(Dialog::StopEngine));
    let sent = reached(&ui, Named::Enter);
    assert!(!sent.is_empty());
    assert!(!sent.iter().any(|m| matches!(m, Message::Generate | Message::Go(_))), "{sent:?}");
}

#[test]
fn every_step_of_a_training_works_with_the_keyboard() {
    use lp_core::training::{Subject, TrainingSettings};

    use super::training::{MIRA, finished, mira, opened, own};
    use crate::state::training::{Message as Edit, Step};
    let training = |test: fn(&Edit) -> bool| {
        move |sent: &[Message]| {
            sent.iter().any(|message| matches!(message, Message::Training(edit) if test(edit)))
        }
    };
    let list = reached(&own(vec![mira(6)], vec![]), Named::Enter);
    assert!(training(|edit| matches!(edit, Edit::New))(&list));
    assert!(training(|edit| matches!(edit, Edit::Open(MIRA)))(&list));

    let mut ui = opened(mira(6), vec![]);
    ui.train(Edit::Show(Step::Pictures));
    let sent = reached(&ui, Named::Enter);
    assert!(training(|edit| matches!(edit, Edit::PickFiles))(&sent));
    assert!(training(|edit| matches!(edit, Edit::RemovePicture(_)))(&sent));
    assert!(training(|edit| matches!(edit, Edit::Close))(&sent));

    ui.train(Edit::Show(Step::Texts));
    let sent = reached(&ui, Named::Enter);
    assert!(training(|edit| matches!(edit, Edit::Subject(Subject::Style)))(&sent));
    ui.train(Edit::Show(Step::Train));
    let sent = reached(&ui, Named::Enter);
    let thorough = |edit: &Edit| matches!(edit, Edit::Settings(settings) if *settings == TrainingSettings::THOROUGH);
    assert!(training(thorough)(&sent) && training(|edit| matches!(edit, Edit::Next))(&sent));

    let sent = reached(&finished(), Named::Enter);
    assert!(training(|edit| matches!(edit, Edit::Large(Some(_))))(&sent));
    assert!(training(|edit| matches!(edit, Edit::Keep(_)))(&sent));
}
