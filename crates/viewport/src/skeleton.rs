//! The bones of a character, and where a pose puts them.
//!
//! A model is kept as it stands in rest. A pose is a table with one matrix for every bone that
//! takes the surface from there to its new place; the graphics card applies it to every corner.

use lp_core::movement::Act;
use lp_core::rig::{Bone, Move};

use crate::math::{Mat4, Vec3, vec3};
use crate::movement::{self, FEET, Moment};

/// As many bones as the table of the graphics card holds. Characters for games have fewer.
pub const MAX_BONES: usize = 256;
/// Bytes of the `Bones` of `skin.wgsl`.
pub const TABLE: usize = MAX_BONES * 64;

#[derive(Debug, Clone, PartialEq)]
pub struct Skeleton {
    /// In the order of the file, which is how the corners of the surface name them.
    joints: Vec<Joint>,
    /// All joints, parents before their children.
    order: Vec<usize>,
    /// Where each [`Bone`] is in `joints`.
    bones: [usize; Bone::ALL.len()],
}

/// A bone of the file: one of [`Bone`], or any other that the file has, such as a finger.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Joint {
    /// Index of the bone it hangs on.
    pub parent: Option<usize>,
    /// Where it begins in rest, in the space of the model.
    pub head: Vec3,
    /// How far the surface that follows it reaches from its head.
    pub reach: f32,
}

impl Skeleton {
    /// `None` unless every parent is another joint and no joint is its own ancestor.
    /// `named` finds the joint of a bone.
    pub fn new(joints: Vec<Joint>, named: impl Fn(Bone) -> Option<usize>) -> Option<Self> {
        if joints.is_empty() || joints.len() > MAX_BONES {
            return None;
        }
        let mut bones = [0; Bone::ALL.len()];
        for bone in Bone::ALL {
            bones[bone as usize] = named(bone).filter(|joint| *joint < joints.len())?;
        }
        let order = parents_first(&joints)?;
        Some(Self { joints, order, bones })
    }

    pub fn joint(&self, bone: Bone) -> usize {
        self.bones[bone as usize]
    }

    /// Tells how far the surface reaches that follows a joint.
    pub fn reaches(&mut self, joint: usize, point: Vec3) {
        if let Some(joint) = self.joints.get_mut(joint) {
            joint.reach = joint.reach.max((point - joint.head).length());
        }
    }

    /// The table of a pose, or of a movement that has been playing for some seconds.
    pub fn act(&self, act: Act, seconds: f32) -> Posed {
        match act {
            Act::Pose(pose) => self.posed(&pose.moves()),
            Act::Movement(movement) => match movement::at(movement, seconds) {
                Some(moment) => self.play(&moment),
                None => self.posed(&[]),
            },
        }
    }

    /// Puts a moment of a movement onto this character. `python/tools/movements.py` does the same
    /// for exports, so that they show what was seen here.
    ///
    /// Every bone turns as far as that of the figure which the movement was made with. The arms of
    /// that figure are stretched out to the sides, so those of the character are taken there first.
    fn play(&self, moment: &Moment) -> Posed {
        let head = |bone: Bone| self.joints[self.joint(bone)].head;
        let stretched = |bone: Bone| {
            let bone = match bone {
                Bone::LeftUpperArm | Bone::LeftLowerArm => bone,
                Bone::RightUpperArm | Bone::RightLowerArm => bone,
                Bone::LeftHand => Bone::LeftLowerArm,
                Bone::RightHand => Bone::RightLowerArm,
                _ => return Mat4::IDENTITY,
            };
            let side = if bone < Bone::RightShoulder { 1.0 } else { -1.0 };
            let now = self.along(bone);
            now.map_or(Mat4::IDENTITY, |now| Mat4::turn_between(now, vec3(side, 0.0, 0.0)))
        };
        let mut named = vec![None; self.joints.len()];
        for bone in Bone::ALL.into_iter().skip(1) {
            named[self.joint(bone)] = Some(bone);
        }
        let ground = head(Bone::Root).y;
        let height = head(Bone::Hips).y - ground;
        let from_rest = self.placed(|index, with_parent| {
            let bone = named[index]?;
            let rest = self.joints[index].head;
            let place = match bone {
                Bone::Hips => {
                    let by = moment.hips * height;
                    vec3(rest.x + by.x, ground + by.y, rest.z + by.z)
                }
                _ => with_parent.point(rest),
            };
            let turn = moment.turned[bone as usize] * stretched(bone);
            Some(Mat4::moved(place) * turn * Mat4::moved(-rest))
        });
        // Longer or shorter legs would sink into the ground or float above it.
        self.standing(from_rest, moment.rise * height)
    }

    /// Asks for every joint, parents first, where it goes. `None` lets it follow its parent.
    fn placed(&self, place: impl Fn(usize, Mat4) -> Option<Mat4>) -> Vec<Mat4> {
        let mut from_rest = vec![Mat4::IDENTITY; self.joints.len()];
        for &index in &self.order {
            let parent = self.joints[index].parent;
            let with_parent = parent.map_or(Mat4::IDENTITY, |parent| from_rest[parent]);
            from_rest[index] = place(index, with_parent).unwrap_or(with_parent);
        }
        from_rest
    }

    /// Moves the character up or down until its lowest foot is `rise` above where it is in rest.
    fn standing(&self, from_rest: Vec<Mat4>, rise: f32) -> Posed {
        let above = |bone: Bone| {
            let head = self.joints[self.joint(bone)].head;
            from_rest[self.joint(bone)].point(head).y - head.y
        };
        let lowest = FEET.map(above).into_iter().fold(f32::INFINITY, f32::min);
        let up = Mat4::moved(Vec3::UP * (rise - lowest));
        // The root stays where the game has put the character.
        let root = self.joint(Bone::Root);
        let all = from_rest.into_iter().enumerate();
        Posed { from_rest: all.map(|(at, m)| if at == root { m } else { up * m }).collect() }
    }

    /// Moves the bones as `lp_core::rig` describes it, and then the whole character until its
    /// lowest foot is as high as in rest.
    pub fn posed(&self, moves: &[(Bone, Move)]) -> Posed {
        let mut wanted = vec![None; self.joints.len()];
        for (bone, change) in moves {
            wanted[self.joint(*bone)] = Some((*bone, *change));
        }
        let from_rest = self.placed(|index, with_parent| {
            let (bone, change) = wanted[index]?;
            let own = match change {
                Move::Turn(axis, degrees) if degrees.is_finite() => {
                    Mat4::turn(Vec3::from(axis).direction()?, degrees.to_radians())
                }
                Move::Turn(..) => return None,
                Move::Point(towards) => {
                    let now = with_parent.vector(self.along(bone)?).direction()?;
                    Mat4::turn_between(now, Vec3::from(towards).direction()?)
                }
            };
            // A bone turns around its head, where its parent has put it.
            let head = with_parent.point(self.joints[index].head);
            Some(Mat4::moved(head) * own * Mat4::moved(-head) * with_parent)
        });
        self.standing(from_rest, 0.0)
    }

    /// The direction of a bone in rest: from its head to the head of the next bone, or for the
    /// last bone of a limb the direction in which it leaves the bone before.
    fn along(&self, bone: Bone) -> Option<Vec3> {
        let head = |bone: Bone| self.joints[self.joint(bone)].head;
        let next = Bone::ALL.into_iter().find(|other| other.parent() == Some(bone));
        let (from, to) = match next {
            Some(next) => (head(bone), head(next)),
            None => (head(bone.parent()?), head(bone)),
        };
        (to - from).direction()
    }
}

/// The order in which every joint comes after the one it hangs on.
fn parents_first(joints: &[Joint]) -> Option<Vec<usize>> {
    let mut children = vec![Vec::new(); joints.len()];
    let mut waiting = Vec::new();
    for (index, joint) in joints.iter().enumerate() {
        match joint.parent {
            Some(parent) => children.get_mut(parent)?.push(index),
            None => waiting.push(index),
        }
    }
    let mut order = Vec::with_capacity(joints.len());
    while let Some(index) = waiting.pop() {
        order.push(index);
        waiting.extend(&children[index]);
    }
    // Joints that hang on each other in a ring are never reached.
    (order.len() == joints.len()).then_some(order)
}

/// A pose: for every joint, from where the surface is in rest to where it is now.
#[derive(Debug, Clone, PartialEq)]
pub struct Posed {
    pub from_rest: Vec<Mat4>,
}

impl Posed {
    /// The `Bones` of `skin.wgsl`.
    pub fn table(&self) -> Vec<u8> {
        let numbers = self.from_rest.iter().take(MAX_BONES).flat_map(|matrix| matrix.array());
        let mut bytes: Vec<u8> = numbers.flat_map(f32::to_le_bytes).collect();
        bytes.resize(TABLE, 0);
        bytes
    }

    /// The radius of a ball around `centre` that holds the posed character.
    pub fn radius(&self, skeleton: &Skeleton, centre: Vec3) -> f32 {
        let reach = |(joint, from_rest): (&Joint, &Mat4)| {
            (from_rest.point(joint.head) - centre).length() + joint.reach
        };
        skeleton.joints.iter().zip(&self.from_rest).map(reach).fold(0.0, f32::max)
    }
}

#[cfg(test)]
pub mod tests {
    use lp_core::Movement;
    use lp_core::rig::Pose;

    use super::*;

    /// Where the bones of a person of 1.8 metres begin who stands with the arms stretched out
    /// to the sides.
    pub fn head(bone: Bone) -> Vec3 {
        let side = if (bone as usize) < Bone::RightShoulder as usize { 1.0 } else { -1.0 };
        let [x, y, z] = match bone {
            Bone::Root => [0.0, 0.0, 0.0],
            Bone::Hips => [0.0, 1.0, 0.0],
            Bone::Spine => [0.0, 1.1, 0.0],
            Bone::Chest => [0.0, 1.2, 0.0],
            Bone::UpperChest => [0.0, 1.3, 0.0],
            Bone::Neck => [0.0, 1.5, 0.0],
            Bone::Head => [0.0, 1.6, 0.0],
            Bone::LeftShoulder | Bone::RightShoulder => [0.03, 1.45, 0.0],
            Bone::LeftUpperArm | Bone::RightUpperArm => [0.2, 1.45, 0.0],
            Bone::LeftLowerArm | Bone::RightLowerArm => [0.5, 1.45, 0.0],
            Bone::LeftHand | Bone::RightHand => [0.75, 1.45, 0.0],
            Bone::LeftUpperLeg | Bone::RightUpperLeg => [0.1, 0.95, 0.0],
            Bone::LeftLowerLeg | Bone::RightLowerLeg => [0.1, 0.5, 0.0],
            Bone::LeftFoot | Bone::RightFoot => [0.1, 0.1, 0.0],
            Bone::LeftToes | Bone::RightToes => [0.1, 0.02, 0.12],
        };
        vec3(x * side, y, z)
    }

    pub fn person() -> Skeleton {
        let joint = |bone: Bone| Joint {
            parent: bone.parent().map(|parent| parent as usize),
            head: head(bone),
            reach: 0.1,
        };
        Skeleton::new(Bone::ALL.map(joint).to_vec(), |bone| Some(bone as usize)).unwrap()
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    /// Where the head of a bone is in a pose.
    fn posed_head(posed: &Posed, bone: Bone) -> Vec3 {
        posed.from_rest[bone as usize].point(head(bone))
    }

    #[test]
    fn bones_without_a_move_follow_their_parent() {
        let person = person();
        // The upper arm points straight down: the elbow hangs 0.3 below the shoulder and the
        // wrist a further 0.25.
        let posed = person.posed(&[(Bone::LeftUpperArm, Move::Point([0.0, -1.0, 0.0]))]);
        assert!(close(posed_head(&posed, Bone::LeftUpperArm), vec3(0.2, 1.45, 0.0)));
        assert!(close(posed_head(&posed, Bone::LeftLowerArm), vec3(0.2, 1.15, 0.0)));
        assert!(close(posed_head(&posed, Bone::LeftHand), vec3(0.2, 0.9, 0.0)));
        // A point of the surface that was 0.05 above the middle of the forearm is now on its
        // outer side.
        let skin = posed.from_rest[Bone::LeftLowerArm as usize].point(vec3(0.6, 1.5, 0.0));
        assert!(close(skin, vec3(0.25, 1.05, 0.0)), "{skin:?}");
        // Everything else stays.
        for bone in [Bone::Head, Bone::RightHand, Bone::LeftToes, Bone::LeftShoulder] {
            assert_eq!(posed.from_rest[bone as usize], Mat4::IDENTITY, "{bone:?}");
        }
    }

    #[test]
    fn a_bone_that_points_somewhere_starts_from_where_its_parent_put_it() {
        let person = person();
        // The upper arm hangs, and the forearm points forward: a right angle at the elbow.
        let moves = [
            (Bone::LeftUpperArm, Move::Point([0.0, -1.0, 0.0])),
            (Bone::LeftLowerArm, Move::Point([0.0, 0.0, 2.0])),
        ];
        let posed = person.posed(&moves);
        assert!(close(posed_head(&posed, Bone::LeftLowerArm), vec3(0.2, 1.15, 0.0)));
        assert!(close(posed_head(&posed, Bone::LeftHand), vec3(0.2, 1.15, 0.25)));
        // The shortest way from down to forward turns around the axis from left to right, so
        // what was in front of the forearm in rest now is above it.
        let skin = posed.from_rest[Bone::LeftLowerArm as usize].vector(vec3(0.0, 0.0, 1.0));
        assert!(close(skin, vec3(0.0, 1.0, 0.0)), "{skin:?}");
    }

    #[test]
    fn turns_come_on_top_of_the_parent() {
        let person = person();
        let quarter = Move::Turn([0.0, 2.0, 0.0], 90.0);
        let posed = person.posed(&[(Bone::Spine, quarter)]);
        // The left arm now reaches forward... no: a quarter turn against the clock, seen from
        // above, takes the left side (+X) to the back (-Z).
        let wrist = posed_head(&posed, Bone::LeftHand);
        assert!(close(wrist, vec3(0.0, 1.45, -0.75)), "{wrist:?}");
        assert!(close(posed_head(&posed, Bone::LeftUpperLeg), head(Bone::LeftUpperLeg)));

        // Two turns of a quarter, one on the spine and one on the chest, make a half.
        let posed = person.posed(&[(Bone::Spine, quarter), (Bone::Chest, quarter)]);
        let wrist = posed_head(&posed, Bone::LeftHand);
        assert!(close(wrist, vec3(-0.75, 1.45, 0.0)), "{wrist:?}");
        // The axis is one of the model, not of the turned parent: after the spine has turned
        // by a quarter, leaning around the axis from right to left still leans forward.
        let lean = Move::Turn([1.0, 0.0, 0.0], 90.0);
        let posed = person.posed(&[(Bone::Spine, quarter), (Bone::Chest, lean)]);
        let neck = posed_head(&posed, Bone::Neck);
        assert!(close(neck, vec3(0.0, 1.2, 0.3)), "{neck:?}");
    }

    #[test]
    fn the_lowest_foot_stays_on_the_ground() {
        let person = person();
        // Both thighs forward and level, the shins hanging: sitting on a chair. The ankles
        // would be 0.45 higher than in rest, so everything comes down by that.
        let forward = Move::Point([0.0, 0.0, 1.0]);
        let down = Move::Point([0.0, -1.0, 0.0]);
        let sitting = [
            (Bone::LeftUpperLeg, forward),
            (Bone::LeftLowerLeg, down),
            (Bone::RightUpperLeg, forward),
            (Bone::RightLowerLeg, down),
        ];
        let posed = person.posed(&sitting);
        assert!(close(posed_head(&posed, Bone::Hips), vec3(0.0, 0.55, 0.0)));
        assert!(close(posed_head(&posed, Bone::LeftFoot), vec3(0.1, 0.1, 0.45)));
        assert!(close(posed_head(&posed, Bone::Head), vec3(0.0, 1.15, 0.0)));

        // One leg is lifted: the other one still stands, and nothing comes down.
        let posed = person.posed(&sitting[..2]);
        assert!(close(posed_head(&posed, Bone::Hips), head(Bone::Hips)));
        assert!(close(posed_head(&posed, Bone::LeftFoot), vec3(0.1, 0.55, 0.45)));

        // On the tips of the toes: the ankle rises, the toes stay where they were.
        let tips = [(Bone::LeftFoot, down), (Bone::RightFoot, down)];
        let posed = person.posed(&tips);
        let (ankle, toes) =
            (posed_head(&posed, Bone::LeftFoot), posed_head(&posed, Bone::LeftToes));
        assert!((toes.y - 0.02).abs() < 1e-4 && ankle.y > 0.15, "{ankle:?} {toes:?}");
    }

    #[test]
    fn every_pose_keeps_the_bones_as_long_as_they_are() {
        let person = person();
        let rest = person.act(Act::default(), 3.0);
        assert!(rest.from_rest.iter().all(|at| *at == Mat4::IDENTITY));
        for act in every_act() {
            for seconds in [0.0, 0.3, 0.77, f32::NAN] {
                let posed = person.act(act, seconds);
                assert_eq!(posed.table().len(), TABLE);
                for bone in Bone::ALL {
                    let matrix = &posed.from_rest[bone as usize];
                    assert!(matrix.is_finite() && !matrix.mirrors(), "{act:?} {bone:?}");
                    // The root stays on the ground while the hips move.
                    let Some(parent) = bone.parent().filter(|_| bone != Bone::Hips) else {
                        continue;
                    };
                    let before = (head(bone) - head(parent)).length();
                    let after = (posed_head(&posed, bone) - posed_head(&posed, parent)).length();
                    assert!((before - after).abs() < 1e-4, "{act:?} {bone:?}");
                }
                let lowest = FEET.map(|foot| posed_head(&posed, foot).y - head(foot).y);
                let lowest = lowest.into_iter().fold(f32::INFINITY, f32::min);
                assert!(lowest.abs() < 1e-4 || act.moves(), "{act:?}: {lowest}");
                assert_eq!(posed.from_rest[Bone::Root as usize], Mat4::IDENTITY);
                let radius = posed.radius(&person, vec3(0.0, 0.9, 0.0));
                assert!((0.9..2.2).contains(&radius), "{act:?}: {radius}");
            }
        }
    }

    fn every_act() -> impl Iterator<Item = Act> {
        let poses = Pose::ALL.into_iter().map(Act::from);
        poses.chain(Movement::all().iter().map(Act::from))
    }

    /// A skeleton with these places of its bones.
    fn skeleton(head: impl Fn(Bone) -> Vec3) -> Skeleton {
        let joint = |bone: Bone| Joint {
            parent: bone.parent().map(|parent| parent as usize),
            head: head(bone),
            reach: 0.1,
        };
        Skeleton::new(Bone::ALL.map(joint).to_vec(), |bone| Some(bone as usize)).unwrap()
    }

    /// The directions of the limbs of a character, which are what a movement looks like.
    fn limbs(skeleton: &Skeleton, act: Act, seconds: f32) -> Vec<Vec3> {
        let posed = skeleton.act(act, seconds);
        let at =
            |bone: Bone| posed.from_rest[bone as usize].point(skeleton.joints[bone as usize].head);
        let ends = [
            (Bone::LeftUpperArm, Bone::LeftLowerArm),
            (Bone::LeftLowerArm, Bone::LeftHand),
            (Bone::RightUpperArm, Bone::RightLowerArm),
            (Bone::RightLowerArm, Bone::RightHand),
            (Bone::LeftUpperLeg, Bone::LeftLowerLeg),
            (Bone::RightLowerLeg, Bone::RightFoot),
        ];
        ends.map(|(from, to)| (at(to) - at(from)).direction().unwrap()).to_vec()
    }

    /// The same person with hanging arms, which are bent forward a little.
    fn hanging() -> Skeleton {
        skeleton(|bone| {
            let side = if bone < Bone::RightShoulder { 1.0 } else { -1.0 };
            match bone {
                Bone::LeftLowerArm | Bone::RightLowerArm => vec3(0.25 * side, 1.16, 0.0),
                Bone::LeftHand | Bone::RightHand => vec3(0.27 * side, 0.92, 0.06),
                other => head(other),
            }
        })
    }

    #[test]
    fn a_movement_looks_the_same_however_the_arms_were_made() {
        let hanging = hanging();
        for id in ["walk", "punch", "dance", "climb_ledge", "die"] {
            let act = Movement::find(id).unwrap().into();
            for seconds in [0.0, 0.2, 0.5] {
                let both = limbs(&person(), act, seconds).into_iter();
                for (a, b) in both.zip(limbs(&hanging, act, seconds)) {
                    assert!(close(a, b), "{id} after {seconds}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn an_export_puts_the_bones_where_they_are_shown() {
        // Computed by `python/tools/movements.py`, at thirty frames a second.
        let exported = [
            (Bone::Head, "punch", 10, [-0.0548, 1.4997, 0.0903]),
            (Bone::LeftHand, "punch", 10, [0.0418, 1.3677, 0.7763]),
            (Bone::RightToes, "punch", 10, [-0.2873, 0.0194, -0.1317]),
            (Bone::LeftHand, "roll", 15, [0.2417, 0.2738, -0.1409]),
            (Bone::RightLowerArm, "roll", 15, [-0.3853, 0.5931, 0.0229]),
            (Bone::RightToes, "roll", 15, [-0.2161, 1.0095, -0.7355]),
            (Bone::Head, "run", 7, [-0.0566, 1.5114, 0.2570]),
            (Bone::LeftHand, "run", 7, [0.2683, 0.9873, 0.3330]),
            (Bone::RightToes, "run", 7, [-0.1074, 0.3824, 0.5385]),
            (Bone::LeftHand, "climb_ledge", 20, [0.4406, 1.0476, -0.1146]),
            (Bone::RightToes, "climb_ledge", 20, [-0.0897, 0.3456, -0.7996]),
        ];
        let person = hanging();
        for (bone, id, frame, place) in exported {
            let posed = person.act(Movement::find(id).unwrap().into(), frame as f32 / 30.0);
            let head = person.joints[bone as usize].head;
            let shown = posed.from_rest[bone as usize].point(head);
            assert!((shown - place.into()).length() < 5e-4, "{id} {bone:?}: {shown:?}");
        }
    }

    #[test]
    fn long_and_short_legs_stand_on_the_ground() {
        // Hips at half the height, and the shoulders where they were.
        let short = skeleton(|bone| {
            let at = head(bone);
            let is_leg = bone.name().contains("Leg") || bone.name().contains("Foot");
            if is_leg || bone == Bone::Hips { vec3(at.x, at.y * 0.5, at.z) } else { at }
        });
        for (person, height) in [(person(), 1.0), (short, 0.5)] {
            for (id, most) in [("idle", 0.01), ("walk", 0.02), ("dance", 0.1), ("crouch", 0.05)] {
                let movement = Movement::find(id).unwrap();
                for step in 0..20 {
                    let seconds = movement.seconds * step as f32 / 20.0;
                    let posed = person.act(movement.into(), seconds);
                    let above = |foot: Bone| {
                        let head = person.joints[foot as usize].head;
                        posed.from_rest[foot as usize].point(head).y - head.y
                    };
                    let lowest = FEET.map(above).into_iter().fold(f32::INFINITY, f32::min);
                    let wrong = !(-0.02..most).contains(&(lowest / height));
                    assert!(!wrong, "{id} after {seconds}: {lowest}");
                }
            }
        }
    }

    #[test]
    fn a_walk_walks() {
        let walk = Movement::find("walk").unwrap();
        let person = person();
        let after = |share: f32| person.act(walk.into(), walk.seconds * share);
        // One foot is in front of the other one, and half a round later it is behind it.
        let ahead = |posed: &Posed| {
            posed_head(posed, Bone::LeftFoot).z - posed_head(posed, Bone::RightFoot).z
        };
        let steps: Vec<f32> = (0..8).map(|step| ahead(&after(step as f32 / 8.0))).collect();
        let (most, least) =
            (steps.iter().copied().fold(0.0, f32::max), steps.iter().copied().fold(0.0, f32::min));
        assert!(most > 0.25 && least < -0.25, "{steps:?}");
        for step in 0..4 {
            assert!((steps[step] + steps[step + 4]).abs() < 0.1, "{steps:?}");
        }
        // The arms hang, and the head stays up.
        let hand = posed_head(&after(0.0), Bone::LeftHand);
        assert!(hand.y < 1.1 && hand.x > 0.1, "{hand:?}");
        assert!(posed_head(&after(0.3), Bone::Head).y > 1.5);
        // The end is the beginning.
        assert!(close(
            posed_head(&after(0.0), Bone::LeftToes),
            posed_head(&after(1.0), Bone::LeftToes)
        ));
    }

    #[test]
    fn broken_skeletons_are_refused() {
        let joint = |parent: Option<usize>| Joint { parent, head: Vec3::ZERO, reach: 0.0 };
        let all = |_: Bone| Some(0);
        assert!(Skeleton::new(vec![joint(None)], all).is_some());
        assert!(Skeleton::new(Vec::new(), all).is_none());
        // A joint that hangs on itself, two that hang on each other, one on nothing.
        assert!(Skeleton::new(vec![joint(Some(0))], all).is_none());
        assert!(Skeleton::new(vec![joint(None), joint(Some(2)), joint(Some(1))], all).is_none());
        assert!(Skeleton::new(vec![joint(None), joint(Some(7))], all).is_none());
        // A bone is missing, or is said to be where there is none.
        assert!(
            Skeleton::new(vec![joint(None)], |bone| (bone != Bone::Neck).then_some(0)).is_none()
        );
        assert!(Skeleton::new(vec![joint(None)], |_| Some(1)).is_none());
        assert!(Skeleton::new(vec![joint(None); MAX_BONES + 1], all).is_none());
        // Bones may come in any order.
        let order = Skeleton::new(vec![joint(Some(2)), joint(Some(0)), joint(None)], all).unwrap();
        assert_eq!(order.order, [2, 0, 1]);
    }
}
