//! Step 5: the user moves the joints of a character to their places and tries out the result.

use iced::widget::{column, container, row, toggler};
use iced::{Alignment, Element, Fill};
use lp_core::Movement;
use lp_core::movement::Act;
use lp_core::rig::{Joint, Pose};
use lp_viewport::Side;
use lucide_icons::Icon;

use super::{Edit, edit, setting};
use crate::state::studio::skeleton::{Bend, Message as Change};
use crate::state::{Message, State, export};
use crate::theme::{self, color, space};
use crate::view::create::Fit;
use crate::widgets::focus::Focus;
use crate::widgets::{
    Kind, action, body, caption, gap, label, note, scroll, segmented, soft, tile,
};

fn change(message: Change) -> Message {
    edit(Edit::Skeleton(message))
}

/// What a joint is called, and where it belongs.
fn about(joint: Joint) -> (&'static str, &'static str) {
    match joint {
        Joint::Hips => ("Hips", "In the middle of the pelvis, a little above the legs."),
        Joint::Chest => ("Chest", "In the middle of the chest, as high as the armpits."),
        Joint::Neck => ("Neck", "Where the neck begins, between the shoulders."),
        Joint::Head => ("Head", "Where the head sits on the neck, as high as the chin."),
        Joint::LeftShoulder => ("Left shoulder", SHOULDER),
        Joint::RightShoulder => ("Right shoulder", SHOULDER),
        Joint::LeftElbow => ("Left elbow", ELBOW),
        Joint::RightElbow => ("Right elbow", ELBOW),
        Joint::LeftWrist => ("Left wrist", WRIST),
        Joint::RightWrist => ("Right wrist", WRIST),
        Joint::LeftHip => ("Left hip", HIP),
        Joint::RightHip => ("Right hip", HIP),
        Joint::LeftKnee => ("Left knee", KNEE),
        Joint::RightKnee => ("Right knee", KNEE),
        Joint::LeftAnkle => ("Left ankle", ANKLE),
        Joint::RightAnkle => ("Right ankle", ANKLE),
        Joint::LeftToes => ("Left toes", TOES),
        Joint::RightToes => ("Right toes", TOES),
    }
}

const SHOULDER: &str = "Where the arm turns, inside the shoulder.";
const ELBOW: &str = "Where the arm bends, in the middle of it.";
const WRIST: &str = "Where the hand begins.";
const HIP: &str = "Where the leg turns, inside the top of the thigh.";
const KNEE: &str = "Where the leg bends, in the middle of it.";
const ANKLE: &str = "Where the foot begins, above the heel.";
const TOES: &str = "Where the toes bend, close to the ground.";

pub fn view(state: &State, fit: Fit) -> Element<'_, Message> {
    if state.places_joints() && state.stage_joints().is_none() && state.is_flat() {
        let text = "This model has no volume, so it cannot get a skeleton.";
        return note(Icon::TriangleAlert, color::TEXT, text).into();
    }
    let content = if state.places_joints() { joints(state, fit) } else { finished(state) };
    column![content, bend(state)].spacing(fit.pick(space::L, space::M)).into()
}

fn joints(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.studio.skeleton;
    let found = state.stage_joints().is_some();
    let unsure = (found && !form.sure).then(|| {
        note(
            Icon::TriangleAlert,
            color::TEXT,
            "Arms or legs could not be recognised, for example because a robe covers them. The \
             joints are where an average person has them. Please check every joint from the front \
             and from the side.",
        )
    });
    let sides = [("Front", Side::Front), ("Side", Side::Left)];
    let sides = row(sides.map(|(name, side)| {
        let look = edit(Edit::From3d(side));
        container(action(Kind::Secondary, name, Some(look)).height(32.0).wide()).width(Fill).into()
    }));
    let task = column![
        soft(if unsure.is_some() {
            "Drag each ring to the middle of the joint."
        } else {
            "Drag each ring to the middle of the joint. Check wrists, elbows and toes, and look \
             from the side too."
        }),
        sides.spacing(space::S),
        unsure
    ];

    let (name, hint) = form.chosen.map_or(
        ("No joint chosen", "Click a ring to see where it belongs. Left is the character's left."),
        about,
    );
    let shade = if form.chosen.is_some() { color::TEXT } else { color::TEXT_SOFT };
    let chosen = column![body(name).color(shade), caption(hint)].spacing(2);
    let chosen = container(chosen).padding([space::S, space::M]).width(Fill).style(theme::hint);

    let other = change(Change::Both(!form.both));
    let pressed = other.clone();
    let switch = toggler(form.both).on_toggle(move |_| pressed.clone()).size(20);
    let switch = Focus::press(switch.style(theme::toggler_style), Some(other)).radius(10.0);
    let both = row![label("Both sides alike"), gap(), switch].align_y(Alignment::Center);
    let undo = (found && form.can_undo()).then_some(change(Change::Undo));
    let again = (found && form.is_changed()).then_some(change(Change::FindAgain));
    let button =
        |kind, name, symbol, message| action(kind, name, message).icon(symbol).height(32.0);
    let back = row![
        button(Kind::Secondary, "Undo", Icon::Undo2, undo),
        button(Kind::Secondary, "Find the joints again", Icon::RotateCcw, again).wide(),
    ];
    column![task.spacing(space::M), chosen, both, back.spacing(space::S)]
        .spacing(fit.pick(space::L, space::M))
        .into()
}

/// The stage shows the finished character, or another version of the object.
fn finished(state: &State) -> Element<'_, Message> {
    let text = if state.stage_act().is_some() {
        "Try the poses and movements below the character. If something bends in the wrong place, \
         move the joints and make the skeleton again."
    } else {
        "A skeleton lets the character move. It is made from the version that is ready for games."
    };
    // The version without a skeleton may have been deleted.
    let back = state.studio.ready.map(|_| {
        let button = action(Kind::Secondary, "Move the joints", Some(edit(Edit::MoveJoints)));
        button.icon(Icon::Bone).height(32.0).wide()
    });
    column![soft(text), back].spacing(space::M).into()
}

fn bend(state: &State) -> Element<'_, Message> {
    let current = state.studio.skeleton.bend;
    let choices = Bend::ALL.map(|bend| {
        let name = match bend {
            Bend::Stiff => "Stiff",
            Bend::Normal => "Normal",
            Bend::Soft => "Soft",
        };
        (None, name, current == bend, change(Change::Bend(bend)))
    });
    let about = match current {
        Bend::Stiff => "For armour and robots: hard parts keep their shape.",
        Bend::Normal => "For most people and animals that stand upright.",
        Bend::Soft => "For wide clothes and big bellies: everything follows gently.",
    };
    let content = column![segmented(choices, true), caption(about)].spacing(space::S);
    setting("How it bends", None, content)
}

/// Highest list of movements: three lines and a part of the fourth, which shows that there is more.
const LIST: f32 = 122.0;

/// Below a character with a skeleton: what it can do.
pub fn acts(state: &State) -> Option<Element<'_, Message>> {
    let current = state.stage_act()?;
    let shown = state.studio.acts;
    let kinds = [("Poses", None)].into_iter();
    let kinds = kinds.chain(Movement::groups().map(|(name, _)| (name, Some(name))));
    let kinds = kinds.map(|(name, kind)| {
        let is_shown = kind == shown;
        let name = label(name).color(if is_shown { color::TEXT } else { color::TEXT_SOFT });
        let tab = tile(
            container(name).padding([0.0, space::M]).center_y(Fill),
            is_shown,
            edit(Edit::Acts(kind)),
        );
        Focus::press(tab.height(28), Some(edit(Edit::Acts(kind)))).into()
    });
    let button = |name: &'static str, act: Act, is_exported: bool| {
        let kind = if act == current { Kind::On } else { Kind::Ghost };
        let button = action(kind, name, Some(edit(Edit::Act(act)))).height(32.0);
        if is_exported { button.icon(Icon::Check).into() } else { button.into() }
    };
    let exported = state.exports.movements();
    let acts: Vec<Element<_>> = match Movement::groups().find(|(name, _)| Some(*name) == shown) {
        Some((_, movements)) => {
            let button = |m: &'static Movement| button(&m.name, m.into(), exported.contains(&m));
            movements.iter().map(button).collect()
        }
        None => Pose::ALL.map(|pose| button(name(pose), pose.into(), false)).into(),
    };
    let acts = row(acts).spacing(space::XS).wrap().vertical_spacing(space::XS);

    let switch = match current {
        Act::Movement(movement) => {
            let is_exported = exported.contains(&movement);
            let change = Message::Export(export::Message::Movement(movement, !is_exported));
            let pressed = change.clone();
            let switch = toggler(is_exported).on_toggle(move |_| pressed.clone()).size(20);
            let switch = Focus::press(switch.style(theme::toggler_style), Some(change));
            let content = row![label("Export this movement"), switch.radius(10.0)];
            let content = content.spacing(space::S).height(28).align_y(Alignment::Center);
            Some(container(content).padding([0.0, space::M]).into())
        }
        Act::Pose(_) => None,
    };
    let kinds = row(kinds.chain(switch)).spacing(space::XS).wrap().vertical_spacing(space::XS);
    // In a small window, a long list leaves room for the character.
    let acts = container(scroll(acts)).max_height(LIST);
    let bar = container(column![kinds, acts].spacing(space::S));
    let bar = bar.padding([space::S, space::L]).width(Fill);
    Some(bar.style(theme::fill(color::WINDOW)).into())
}

fn name(pose: Pose) -> &'static str {
    match pose {
        Pose::Rest => "As made",
        Pose::ArmsDown => "Arms down",
        Pose::ArmsUp => "Arms up",
        Pose::Guard => "Guard",
        Pose::Squat => "Squat",
        Pose::Kick => "Kick",
        Pose::Twist => "Twist",
    }
}
