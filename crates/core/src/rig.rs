//! Characters: the joints that the user places, the skeleton that is made from them, and poses to
//! try it out.
//!
//! [`RIG`] takes a character that was made ready for games and gives it a skeleton. In the result,
//! every mesh `<name>_LOD<n>` hangs on the same skeleton of [`Bone`]s and each of its vertices
//! follows at most four of them. There are no collision shapes. As in every prepared model, the
//! size is in metres, Y points up and the front looks towards +Z, so the left side of the
//! character is at +X.

use std::fmt::Write as _;

/// Workflow name of the job that gives a character its skeleton. It has no template in
/// `workflows/`; its parameters are:
///
/// | Name | Type | Meaning |
/// |---|---|---|
/// | `model` | text | The prepared GLB, relative to the library |
/// | `name` | text | Used for meshes and files; see [`file_name`](crate::asset::file_name) |
/// | `joints` | text | All [`Joints`], see [`Joints::to_text`] |
/// | `softness` | float | How gradually the surface bends, 0 (armour, machines) to 1 |
pub const RIG: &str = "rig_character";

/// A point that the user puts into the character. Left and right are those of the character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Joint {
    /// The middle of the pelvis.
    Hips,
    /// The middle of the chest, as high as the armpits.
    Chest,
    /// Where the neck begins.
    Neck,
    /// Where the skull sits on the neck, as high as the chin.
    Head,
    LeftShoulder,
    LeftElbow,
    LeftWrist,
    /// Where the leg turns in the pelvis.
    LeftHip,
    LeftKnee,
    LeftAnkle,
    /// Where the toes bend.
    LeftToes,
    RightShoulder,
    RightElbow,
    RightWrist,
    RightHip,
    RightKnee,
    RightAnkle,
    RightToes,
}

impl Joint {
    pub const ALL: [Self; 18] = [
        Self::Hips,
        Self::Chest,
        Self::Neck,
        Self::Head,
        Self::LeftShoulder,
        Self::LeftElbow,
        Self::LeftWrist,
        Self::LeftHip,
        Self::LeftKnee,
        Self::LeftAnkle,
        Self::LeftToes,
        Self::RightShoulder,
        Self::RightElbow,
        Self::RightWrist,
        Self::RightHip,
        Self::RightKnee,
        Self::RightAnkle,
        Self::RightToes,
    ];

    /// The word in a job.
    pub fn id(self) -> &'static str {
        match self {
            Self::Hips => "hips",
            Self::Chest => "chest",
            Self::Neck => "neck",
            Self::Head => "head",
            Self::LeftShoulder => "left_shoulder",
            Self::LeftElbow => "left_elbow",
            Self::LeftWrist => "left_wrist",
            Self::LeftHip => "left_hip",
            Self::LeftKnee => "left_knee",
            Self::LeftAnkle => "left_ankle",
            Self::LeftToes => "left_toes",
            Self::RightShoulder => "right_shoulder",
            Self::RightElbow => "right_elbow",
            Self::RightWrist => "right_wrist",
            Self::RightHip => "right_hip",
            Self::RightKnee => "right_knee",
            Self::RightAnkle => "right_ankle",
            Self::RightToes => "right_toes",
        }
    }

    /// The same joint on the other side. `None` for those in the middle.
    pub fn mirrored(self) -> Option<Self> {
        let index = self as usize;
        match index {
            0..4 => None,
            4..11 => Some(Self::ALL[index + 7]),
            _ => Some(Self::ALL[index - 7]),
        }
    }

    /// The joint that this one hangs on, for lines between them.
    pub fn parent(self) -> Option<Self> {
        Some(match self {
            Self::Hips => return None,
            Self::Chest => Self::Hips,
            Self::Neck => Self::Chest,
            Self::Head | Self::LeftShoulder | Self::RightShoulder => Self::Neck,
            Self::LeftHip | Self::RightHip => Self::Hips,
            other => Self::ALL[other as usize - 1],
        })
    }
}

/// A place for every [`Joint`], in metres in the space of the model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Joints([[f32; 3]; 18]);

impl Joints {
    pub fn new(place: impl Fn(Joint) -> [f32; 3]) -> Self {
        Self(Joint::ALL.map(place))
    }

    pub fn get(&self, joint: Joint) -> [f32; 3] {
        self.0[joint as usize]
    }

    pub fn set(&mut self, joint: Joint, place: [f32; 3]) {
        self.0[joint as usize] = place;
    }

    /// Like [`Joints::set`], and does the same on the other side of the plane `x = middle`. Joints
    /// that have no other side move into the plane.
    pub fn set_both(&mut self, joint: Joint, [x, y, z]: [f32; 3], middle: f32) {
        match joint.mirrored() {
            Some(other) => {
                self.set(joint, [x, y, z]);
                self.set(other, [2.0 * middle - x, y, z]);
            }
            None => self.set(joint, [middle, y, z]),
        }
    }

    /// `hips 0 0.95 0.01;chest …`, with tenths of a millimetre. Reading it back gives the same text.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for joint in Joint::ALL {
            let [x, y, z] = self.get(joint).map(|value| {
                // Adding zero turns -0 into 0.
                (f64::from(value) * 10_000.0).round() / 10_000.0 + 0.0
            });
            let gap = if text.is_empty() { "" } else { ";" };
            let _ = write!(text, "{gap}{} {x} {y} {z}", joint.id());
        }
        text
    }

    /// `None` unless every joint has a place.
    pub fn from_text(text: &str) -> Option<Self> {
        let mut places = [None; 18];
        for part in text.split(';') {
            let mut words = part.split_whitespace();
            let id = words.next()?;
            let joint = Joint::ALL.into_iter().find(|joint| joint.id() == id)?;
            let mut place = [0.0; 3];
            for value in &mut place {
                *value = words.next()?.parse().ok().filter(|value: &f32| value.is_finite())?;
            }
            if words.next().is_some() || places[joint as usize].replace(place).is_some() {
                return None;
            }
        }
        let places: Vec<[f32; 3]> = places.into_iter().collect::<Option<_>>()?;
        places.try_into().ok().map(Self)
    }
}

/// The bones of a finished character, parents first. Their names are those of humanoid characters
/// in Godot and Unity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Bone {
    /// On the ground below the hips. Carries the whole character and no surface.
    Root,
    Hips,
    Spine,
    Chest,
    UpperChest,
    Neck,
    Head,
    LeftShoulder,
    LeftUpperArm,
    LeftLowerArm,
    LeftHand,
    LeftUpperLeg,
    LeftLowerLeg,
    LeftFoot,
    LeftToes,
    RightShoulder,
    RightUpperArm,
    RightLowerArm,
    RightHand,
    RightUpperLeg,
    RightLowerLeg,
    RightFoot,
    RightToes,
}

impl Bone {
    pub const ALL: [Self; 23] = [
        Self::Root,
        Self::Hips,
        Self::Spine,
        Self::Chest,
        Self::UpperChest,
        Self::Neck,
        Self::Head,
        Self::LeftShoulder,
        Self::LeftUpperArm,
        Self::LeftLowerArm,
        Self::LeftHand,
        Self::LeftUpperLeg,
        Self::LeftLowerLeg,
        Self::LeftFoot,
        Self::LeftToes,
        Self::RightShoulder,
        Self::RightUpperArm,
        Self::RightLowerArm,
        Self::RightHand,
        Self::RightUpperLeg,
        Self::RightLowerLeg,
        Self::RightFoot,
        Self::RightToes,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Root => "Root",
            Self::Hips => "Hips",
            Self::Spine => "Spine",
            Self::Chest => "Chest",
            Self::UpperChest => "UpperChest",
            Self::Neck => "Neck",
            Self::Head => "Head",
            Self::LeftShoulder => "LeftShoulder",
            Self::LeftUpperArm => "LeftUpperArm",
            Self::LeftLowerArm => "LeftLowerArm",
            Self::LeftHand => "LeftHand",
            Self::LeftUpperLeg => "LeftUpperLeg",
            Self::LeftLowerLeg => "LeftLowerLeg",
            Self::LeftFoot => "LeftFoot",
            Self::LeftToes => "LeftToes",
            Self::RightShoulder => "RightShoulder",
            Self::RightUpperArm => "RightUpperArm",
            Self::RightLowerArm => "RightLowerArm",
            Self::RightHand => "RightHand",
            Self::RightUpperLeg => "RightUpperLeg",
            Self::RightLowerLeg => "RightLowerLeg",
            Self::RightFoot => "RightFoot",
            Self::RightToes => "RightToes",
        }
    }

    pub fn parent(self) -> Option<Self> {
        Some(match self {
            Self::Root => return None,
            Self::LeftShoulder | Self::RightShoulder => Self::UpperChest,
            Self::LeftUpperLeg | Self::RightUpperLeg => Self::Hips,
            other => Self::ALL[other as usize - 1],
        })
    }
}

/// How a bone moves in a pose. Everything is meant in the space of the model: Y up, the front
/// towards +Z, the left side of the character at +X. Bones without a move follow their parent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Move {
    /// Turns the shortest way until the bone points there. So a pose looks the same whether the
    /// arms of the model were made stretched out or hanging down.
    Point([f32; 3]),
    /// Turns by degrees around an axis, on top of what the parent does.
    Turn([f32; 3], f32),
}

/// Poses that show whether a skeleton works. The lowest foot stays on the ground in all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Pose {
    /// As the model was made.
    #[default]
    Rest,
    ArmsDown,
    ArmsUp,
    /// Hands in front of the chest.
    Guard,
    Squat,
    Kick,
    Twist,
    /// Walks on the spot.
    Walk,
}

impl Pose {
    pub const ALL: [Self; 8] = [
        Self::Rest,
        Self::ArmsDown,
        Self::ArmsUp,
        Self::Guard,
        Self::Squat,
        Self::Kick,
        Self::Twist,
        Self::Walk,
    ];

    /// Whether it changes with the time.
    pub fn moves(self) -> bool {
        self == Self::Walk
    }

    /// The moves after some seconds, parents first and at most one for every bone.
    pub fn at(self, seconds: f32) -> Vec<(Bone, Move)> {
        use Move::{Point, Turn};
        const RIGHT_TO_LEFT: [f32; 3] = [1.0, 0.0, 0.0];
        const UP: [f32; 3] = [0.0, 1.0, 0.0];
        /// The same for both sides, given for the left one.
        fn both(moves: &mut Vec<(Bone, Move)>, left: Bone, [x, y, z]: [f32; 3]) {
            moves.push((left, Point([x, y, z])));
            moves.push((Bone::ALL[left as usize + 8], Point([-x, y, z])));
        }
        let mut moves = Vec::new();
        match self {
            Self::Rest => {}
            Self::ArmsDown => {
                both(&mut moves, Bone::LeftUpperArm, [0.34, -1.0, 0.0]);
                both(&mut moves, Bone::LeftLowerArm, [0.16, -1.0, 0.12]);
            }
            Self::ArmsUp => {
                both(&mut moves, Bone::LeftShoulder, [1.0, 0.45, 0.0]);
                both(&mut moves, Bone::LeftUpperArm, [0.45, 1.0, 0.0]);
                both(&mut moves, Bone::LeftLowerArm, [0.1, 1.0, 0.0]);
            }
            Self::Guard => {
                both(&mut moves, Bone::LeftUpperArm, [0.35, -0.8, 0.45]);
                both(&mut moves, Bone::LeftLowerArm, [-0.3, 0.4, 0.85]);
            }
            Self::Squat => {
                moves.push((Bone::Spine, Turn(RIGHT_TO_LEFT, 22.0)));
                both(&mut moves, Bone::LeftUpperArm, [0.25, -0.15, 1.0]);
                both(&mut moves, Bone::LeftLowerArm, [0.0, 0.1, 1.0]);
                both(&mut moves, Bone::LeftUpperLeg, [0.3, -0.12, 1.0]);
                both(&mut moves, Bone::LeftLowerLeg, [0.02, -1.0, -0.45]);
                both(&mut moves, Bone::LeftFoot, [0.15, -0.3, 1.0]);
            }
            Self::Kick => {
                moves.push((Bone::Spine, Turn(RIGHT_TO_LEFT, -8.0)));
                both(&mut moves, Bone::LeftUpperArm, [0.6, -0.8, 0.1]);
                moves.push((Bone::LeftUpperLeg, Point([0.05, -0.15, 1.0])));
                moves.push((Bone::LeftLowerLeg, Point([0.05, -0.1, 1.0])));
            }
            Self::Twist => {
                moves.push((Bone::Spine, Turn(UP, 14.0)));
                moves.push((Bone::Chest, Turn(UP, 14.0)));
                moves.push((Bone::UpperChest, Turn(UP, 12.0)));
                moves.push((Bone::Neck, Turn(UP, 14.0)));
                moves.push((Bone::Head, Turn(UP, 18.0)));
            }
            Self::Walk => {
                let phase = seconds * std::f32::consts::TAU / 1.1;
                moves.push((Bone::Spine, Turn(UP, 5.0 * phase.sin())));
                for (side, left) in [(0, 1.0), (8, -1.0)] {
                    let bone = |bone: Bone| Bone::ALL[bone as usize + side];
                    // Positive while this leg is in front.
                    let swing = left * phase.sin();
                    // Bends while the leg comes forward.
                    let bend = (left * phase.cos()).max(0.0) * 0.9 + 0.08;
                    moves.push((bone(Bone::LeftUpperArm), Point([0.3 * left, -1.0, -0.4 * swing])));
                    let hand = Point([0.14 * left, -1.0, 0.3 - 0.35 * swing]);
                    moves.push((bone(Bone::LeftLowerArm), hand));
                    let thigh = 0.42 * swing + 0.3 * bend;
                    moves.push((bone(Bone::LeftUpperLeg), Point([0.04 * left, -1.0, thigh])));
                    moves.push((bone(Bone::LeftLowerLeg), Point([0.0, -1.0, thigh - 1.1 * bend])));
                }
            }
        }
        moves.sort_by_key(|(bone, _)| *bone);
        moves
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joints_survive_a_job() {
        let joints = Joints::new(|joint| [joint as usize as f32 * 0.1, 1.234_567, -0.000_01]);
        let text = joints.to_text();
        assert!(text.starts_with("hips 0 1.2346 0;chest 0.1 1.2346 0;"), "{text}");
        assert_eq!(Joints::from_text(&text).unwrap().to_text(), text);
        let missing = text.rsplit_once(';').unwrap().0;
        let twice = format!("{text};hips 0 0 0");
        for wrong in
            ["", missing, &twice, &text.replace("1.2346", "NaN"), &text.replace("hips", "x")]
        {
            assert_eq!(Joints::from_text(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn both_sides_stay_mirrored() {
        let mut joints = Joints::new(|_| [0.0; 3]);
        joints.set_both(Joint::LeftKnee, [0.3, 0.5, 0.1], 0.1);
        assert_eq!(joints.get(Joint::LeftKnee), [0.3, 0.5, 0.1]);
        let [x, y, z] = joints.get(Joint::RightKnee);
        assert!((x + 0.1).abs() < 1e-6 && (y, z) == (0.5, 0.1));
        joints.set_both(Joint::Neck, [0.3, 1.5, 0.0], 0.1);
        assert_eq!(joints.get(Joint::Neck), [0.1, 1.5, 0.0]);
        for joint in Joint::ALL {
            let is_left = joint.id().starts_with("left");
            let other = joint.mirrored().map(Joint::id);
            assert_eq!(is_left, other.is_some_and(|id| id.starts_with("right")), "{joint:?}");
            assert_eq!(joint.mirrored().and_then(Joint::mirrored).unwrap_or(joint), joint);
        }
    }

    #[test]
    fn parents_come_first() {
        for (index, bone) in Bone::ALL.into_iter().enumerate() {
            assert_eq!(bone as usize, index);
            assert!(bone.parent().is_none_or(|parent| parent < bone), "{bone:?}");
        }
        assert_eq!(Bone::RightUpperArm.parent(), Some(Bone::RightShoulder));
        for (index, joint) in Joint::ALL.into_iter().enumerate() {
            assert_eq!(joint as usize, index);
            assert!(joint.parent().is_none_or(|parent| parent < joint), "{joint:?}");
        }
        assert_eq!(Joint::RightElbow.parent(), Some(Joint::RightShoulder));
    }

    #[test]
    fn a_pose_moves_every_bone_once() {
        for pose in Pose::ALL {
            let moves = pose.at(0.4);
            assert!(moves.windows(2).all(|pair| pair[0].0 < pair[1].0), "{pose:?}: {moves:?}");
            assert_eq!(pose.moves(), moves != pose.at(0.7), "{pose:?}");
        }
    }
}
