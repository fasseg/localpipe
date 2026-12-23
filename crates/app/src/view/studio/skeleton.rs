//! Step 5: the user moves the joints of a character to their places and tries out the result.

use iced::widget::{column, container, row, toggler};
use iced::{Alignment, Element, Fill};
use lp_core::rig::{Joint, Pose};
use lp_viewport::Side;
use lucide_icons::Icon;

use super::{Edit, edit, setting};
use crate::state::studio::skeleton::{Bend, Message as Change};
use crate::state::{Message, State};
use crate::theme::{self, color, space};
use crate::view::create::Fit;
use crate::widgets::focus::Focus;
use crate::widgets::{Kind, action, body, caption, gap, label, note, segmented, soft};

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
    let text = if state.stage_pose().is_some() {
        "Try the poses below the character. If something bends in the wrong place, move the joints \
         and make the skeleton again."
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

/// Below a character with a skeleton: the poses that it can take.
pub fn poses(state: &State) -> Option<Element<'_, Message>> {
    let current = state.stage_pose()?;
    let poses = Pose::ALL.map(|pose| {
        let name = match pose {
            Pose::Rest => "As made",
            Pose::ArmsDown => "Arms down",
            Pose::ArmsUp => "Arms up",
            Pose::Guard => "Guard",
            Pose::Squat => "Squat",
            Pose::Kick => "Kick",
            Pose::Twist => "Twist",
            Pose::Walk => "Walk",
        };
        let kind = if pose == current { Kind::On } else { Kind::Ghost };
        action(kind, name, Some(edit(Edit::Pose(pose)))).height(32.0).into()
    });
    let poses = row(poses).spacing(space::XS).wrap().vertical_spacing(space::XS);
    let bar = container(poses).padding([space::S, space::L]).width(Fill);
    Some(bar.style(theme::fill(color::WINDOW)).into())
}
