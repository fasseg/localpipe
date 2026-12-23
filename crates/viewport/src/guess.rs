//! Finds the joints of a character from its shape.

mod body;
mod solid;
#[cfg(test)]
mod tests;

use body::{Arm, Body, Leg, Spot, along, between, distance};
use lp_core::rig::{Joint, Joints};
use solid::{RIM, Solid};

use crate::math::Vec3;
use crate::model::{Data, MESH_VERTEX};

/// The joints of a character as far as its shape shows them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Guess {
    pub joints: Joints,
    /// Whether arms, legs and head were recognised. Otherwise the joints are where they would be
    /// in an average person of this size.
    pub sure: bool,
}

/// A level with this many triangles shows all that is needed.
const ENOUGH: usize = 60_000;

/// `None` if the model has no volume.
pub fn joints(model: &Data) -> Option<Guess> {
    guess(&corners(model))
}

/// From triangles with three corners each.
fn guess(corners: &[Vec3]) -> Option<Guess> {
    let solid = Solid::new(corners)?;
    let body = Body::new(&solid);
    let (spots, sure) = spots(&body);
    let joints = Joints::new(|joint| solid.place(spots[joint as usize]).array());
    Some(Guess { joints, sure })
}

/// All joints in cells. What is not recognised is where an average person would have it.
fn spots(body: &Body<'_>) -> ([Spot; 18], bool) {
    let tall = body.tall;
    let ground = RIM as f32 - 0.5;
    let crotch = body.crotch();
    let legs = crotch.and_then(|crotch| Some([body.leg(1.0, crotch)?, body.leg(-1.0, crotch)?]));
    let found = [body.arm(1.0), body.arm(-1.0)];
    let both_arms = matches!(&found, [Some(left), Some(right)] if alike(left, right));
    // If only one arm shows, the other one is most likely the same.
    let arms = match found {
        [Some(left), Some(right)] => Some([left, right]),
        [Some(arm), None] => Some([arm, arm.mirrored(body.middle)]),
        [None, Some(arm)] => Some([arm.mirrored(body.middle), arm]),
        [None, None] => None,
    };

    // Heights above the ground.
    let shoulders = match &arms {
        Some([left, right]) => (left.shoulder[1] + right.shoulder[1]) / 2.0 - ground,
        None => tall * 0.81,
    };
    let narrow = body.neck(ground + shoulders + tall * 0.02, ground + shoulders + tall * 0.13);
    let mut head = shoulders + tall * 0.071;
    if let Some(narrow) = narrow {
        head = (head + narrow - ground + tall * 0.015) / 2.0;
    }
    let neck = shoulders + (head - shoulders) * 0.35;
    // A hat makes the model higher, but not the person in it.
    let person = shoulders / 0.81;
    let trunk =
        |height: f32, down: f32, up: f32| body.trunk(ground + height, tall * down, tall * up);
    let hips = match (&legs, crotch) {
        (Some(_), Some(crotch)) => (crotch - ground) * 1.08 + tall * 0.03,
        _ => person * 0.517,
    };

    let mut spots = [[0.0; 3]; 18];
    let mut set = |joint: Joint, spot: Spot| spots[joint as usize] = spot;
    set(Joint::Hips, trunk(hips, 0.02, 0.09));
    set(Joint::Chest, trunk(shoulders - tall * 0.075, 0.06, 0.06));
    set(Joint::Neck, trunk(neck, 0.03, 0.03));
    set(Joint::Head, trunk(head, 0.02, 0.02));
    for (index, side, first_arm, first_leg) in [
        (0, 1.0, Joint::LeftShoulder, Joint::LeftHip),
        (1, -1.0, Joint::RightShoulder, Joint::RightHip),
    ] {
        let arm = match &arms {
            Some(arms) => [arms[index].shoulder, arms[index].elbow, arms[index].wrist],
            None => hanging_arm(body, side, trunk(shoulders, 0.04, 0.04), person),
        };
        let leg = match (&legs, crotch) {
            (Some(legs), Some(crotch)) => {
                leg(body, &legs[index], crotch, ground, trunk(hips, 0.02, 0.09))
            }
            _ => average_leg(side, trunk(hips, 0.02, 0.09), person, ground),
        };
        for (step, spot) in arm.into_iter().enumerate() {
            set(Joint::ALL[first_arm as usize + step], spot);
        }
        for (step, spot) in leg.into_iter().enumerate() {
            set(Joint::ALL[first_leg as usize + step], spot);
        }
    }
    even_out(&mut spots, body.middle, tall * 0.03);
    for spot in &mut spots {
        *spot = body.solid.inside(*spot, tall * 0.08).unwrap_or(*spot);
    }
    let above = tall - shoulders;
    let has_head = above > tall * 0.08 && above < tall * 0.5;
    let sure = both_arms && legs.is_some() && has_head;
    (spots, sure)
}

/// Hip, knee, ankle and toes.
fn leg(body: &Body<'_>, leg: &Leg, crotch: f32, ground: f32, hips: Spot) -> [Spot; 4] {
    let mut hip = along(&leg.line, crotch);
    // The legs turn a bit above the crotch and closer together than their middles are.
    hip[0] = body.middle + (hip[0] - body.middle) * 0.82;
    hip[1] = ground + (crotch - ground) * 1.08;
    hip[2] = (hip[2] + hips[2]) / 2.0;
    let knee = along(&leg.line, leg.ankle[1] + (hip[1] - leg.ankle[1]) * 0.525);
    [hip, knee, leg.ankle, leg.toes]
}

fn average_leg(side: f32, [middle, _, front]: Spot, person: f32, ground: f32) -> [Spot; 4] {
    [(0.05, 0.483, 0.0), (0.07, 0.268, 0.005), (0.09, 0.05, -0.015), (0.105, 0.016, 0.07)]
        .map(|(x, y, z)| [middle + side * person * x, ground + person * y, front + person * z])
}

/// Shoulder, elbow and wrist of an arm that does not stand out from the body.
fn hanging_arm(body: &Body<'_>, side: f32, [middle, y, z]: Spot, person: f32) -> [Spot; 3] {
    [(0.1, 0.0), (0.13, 0.17), (0.15, 0.32)].map(|(out, down)| {
        let y = y - person * down;
        let edge = (body.edge(side, y) - person * 0.03).clamp(person * out * 0.7, person * 0.2);
        let out = if down > 0.0 { edge } else { person * out };
        [middle + side * out, y, z]
    })
}

/// Whether both arms are about equally long. A sword would make one of them longer.
fn alike(left: &Arm, right: &Arm) -> bool {
    let [left, right] = [left, right].map(|arm| distance(arm.shoulder, arm.wrist));
    left.min(right) > left.max(right) * 0.8
}

/// Most characters are the same on both sides, so small differences are errors.
fn even_out(spots: &mut [Spot; 18], middle: f32, most: f32) {
    for joint in Joint::ALL {
        let Some(other) = joint.mirrored().filter(|other| *other > joint) else { continue };
        let [x, y, z] = spots[other as usize];
        let mirrored = [2.0 * middle - x, y, z];
        if distance(spots[joint as usize], mirrored) < most {
            let [x, y, z] = between(spots[joint as usize], mirrored, 0.5);
            spots[joint as usize] = [x, y, z];
            spots[other as usize] = [2.0 * middle - x, y, z];
        }
    }
}

/// The triangles of the most detailed level that is not needlessly large.
fn corners(model: &Data) -> Vec<Vec3> {
    let small = model.levels.iter().position(|level| level.triangles <= ENOUGH);
    let level = small.unwrap_or(model.levels.len().saturating_sub(1));
    let Some(mesh) = model.meshes.get(level) else { return Vec::new() };
    let number = |bytes: &[u8], at: usize| {
        f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    };
    let place = |bytes: &[u8]| Vec3::from([0, 4, 8].map(|at| number(bytes, at)));
    mesh.vertices.chunks_exact(MESH_VERTEX).map(place).collect()
}
