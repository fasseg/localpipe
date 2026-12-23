//! The joints of a character as handles on top of the model: where they are drawn, which one
//! the cursor takes, and where a joint goes that is dragged.

use iced::{Point, Size, Vector};
use lp_core::rig::{Joint, Joints};

use crate::camera::{Eye, Subject};
use crate::gpu::MARK;
use crate::math::Vec3;
use crate::tree::{Crossing, Tree};

/// What the user does with the joints. The application keeps them and mirrors them if it wants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JointEvent {
    /// A joint was clicked, or the space next to all of them.
    Choose(Option<Joint>),
    /// A joint is dragged to this place, in metres in the space of the model.
    Place(Joint, [f32; 3]),
}

/// Sizes of a mark in logical pixels: the radius of its ring, half the width of the band of
/// the ring, and the radius of the dot in its middle.
const RING: [f32; 3] = [5.0, 1.0, 1.25];
/// The same under the cursor or when chosen.
const RING_ACTIVE: [f32; 3] = [7.5, 1.25, 1.5];
/// Half the width of the lines between joints.
const LINE: f32 = 0.75;
/// Space between a ring and the lines that lead to it.
const LINE_GAP: f32 = 2.5;
/// How near to the middle of a joint the cursor takes it.
const GRASP: f32 = 13.0;
/// The chosen joint is taken as if it were this much nearer, so that it can be taken out of
/// a heap of others.
const CHOSEN_NEARER: f32 = 6.0;

/// Parts of the model that a line of sight passes within this distance of each other count as
/// one, and what is thinner than `THIN` is no limb but a shell, such as cloth. Both in radii
/// of the model: for a person about one and two centimetres.
const GAP: f32 = 0.01;
const THIN: f32 = 0.02;
/// How far from the middle of the model a joint may be dragged, in radii.
const REACH: f32 = 1.5;

/// The colours of the marks, as a screen shows them: the middle of the body, its left and
/// its right side.
const MIDDLE: [u8; 3] = [0xf2, 0xf2, 0xf2];
const LEFT: [u8; 3] = [0xff, 0xb4, 0x54];
const RIGHT: [u8; 3] = [0x5c, 0xc8, 0xff];
/// How much of its colour fills a ring that is chosen.
const CHOSEN_FILL: f32 = 0.55;
const LINE_STRENGTH: f32 = 0.85;

/// Which joints stand out.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Active {
    pub chosen: Option<Joint>,
    /// Under the cursor, or held by it.
    pub hovered: Option<Joint>,
}

impl Active {
    fn is(&self, joint: Joint) -> bool {
        self.chosen == Some(joint) || self.hovered == Some(joint)
    }

    /// The joints whose names are shown: the one that the cursor is at, and the chosen one.
    pub fn named(&self) -> impl Iterator<Item = Joint> {
        let chosen = self.chosen.filter(|chosen| self.hovered != Some(*chosen));
        self.hovered.into_iter().chain(chosen)
    }
}

/// What the user reads next to a joint.
pub fn name(joint: Joint) -> &'static str {
    match joint {
        Joint::Hips => "Hips",
        Joint::Chest => "Chest",
        Joint::Neck => "Neck",
        Joint::Head => "Head",
        Joint::LeftShoulder => "Left shoulder",
        Joint::LeftElbow => "Left elbow",
        Joint::LeftWrist => "Left wrist",
        Joint::LeftHip => "Left hip",
        Joint::LeftKnee => "Left knee",
        Joint::LeftAnkle => "Left ankle",
        Joint::LeftToes => "Left toes",
        Joint::RightShoulder => "Right shoulder",
        Joint::RightElbow => "Right elbow",
        Joint::RightWrist => "Right wrist",
        Joint::RightHip => "Right hip",
        Joint::RightKnee => "Right knee",
        Joint::RightAnkle => "Right ankle",
        Joint::RightToes => "Right toes",
    }
}

/// The colour of a joint as light, which is what the graphics card mixes.
fn colour(joint: Joint) -> [f32; 3] {
    let seen = match joint.mirrored() {
        None => MIDDLE,
        Some(other) if joint < other => LEFT,
        Some(_) => RIGHT,
    };
    seen.map(|channel| {
        let value = f32::from(channel) / 255.0;
        if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    })
}

/// How large the ring of a joint is drawn, in logical pixels.
pub fn radius(joint: Joint, active: Active) -> f32 {
    if active.is(joint) { RING_ACTIVE[0] } else { RING[0] }
}

/// Where every joint is in a viewer of `size`, in logical pixels. `None` behind the viewer.
pub fn on_screen(joints: &Joints, eye: &Eye, size: Size) -> [Option<Point>; 18] {
    Joint::ALL.map(|joint| eye.screen(joints.get(joint).into(), size))
}

/// The marks of all joints and the lines between them as `Mark`s of `marks.wgsl`, for a
/// picture with `ratio` pixels per logical one.
pub fn marks(joints: &Joints, active: Active, eye: &Eye, size: Size, ratio: f32) -> Vec<u8> {
    let places = on_screen(joints, eye, size);
    let mut bytes = Vec::with_capacity(MARK * 36);
    let mut mark = |from: Point, to: Point, colour: [f32; 3], strength: f32, shape: [f32; 4]| {
        let numbers = [from.x * ratio, from.y * ratio, to.x * ratio, to.y * ratio];
        let numbers = numbers.into_iter().chain(colour).chain([strength]).chain(shape);
        bytes.extend(numbers.flat_map(f32::to_le_bytes));
    };
    for joint in Joint::ALL {
        let Some(parent) = joint.parent() else { continue };
        let (Some(from), Some(to)) = (places[parent as usize], places[joint as usize]) else {
            continue;
        };
        // From ring to ring, not through them.
        let along = to - from;
        let length = (along.x * along.x + along.y * along.y).sqrt();
        let (start, end) =
            (radius(parent, active) + LINE_GAP, length - radius(joint, active) - LINE_GAP);
        if end - start < 1.0 {
            continue;
        }
        let along = along * (1.0 / length);
        let shape = [LINE * ratio, -1.0, -1.0, -1.0];
        mark(from + along * start, from + along * end, colour(joint), LINE_STRENGTH, shape);
    }
    // Those that stand out lie on top of the others.
    let mut order = Joint::ALL;
    order.sort_by_key(|joint| (active.hovered == Some(*joint), active.chosen == Some(*joint)));
    for joint in order {
        let Some(at) = places[joint as usize] else { continue };
        let [radius, band, dot] = if active.is(joint) { RING_ACTIVE } else { RING };
        let fill = if active.chosen == Some(joint) { CHOSEN_FILL } else { 0.0 };
        mark(at, at, colour(joint), 1.0, [radius * ratio, band * ratio, fill, dot * ratio]);
    }
    bytes
}

/// The joint that a press at `cursor` takes: the nearest within reach, with the chosen one
/// counting as nearer than it is.
pub fn at(places: &[Option<Point>; 18], cursor: Point, chosen: Option<Joint>) -> Option<Joint> {
    let reach = |joint: &Joint| {
        let distance = places[*joint as usize]?.distance(cursor);
        let nearer = if chosen == Some(*joint) { CHOSEN_NEARER } else { 0.0 };
        (distance <= GRASP).then_some((*joint, distance - nearer))
    };
    let within = Joint::ALL.iter().filter_map(reach);
    within.min_by(|one, other| one.1.total_cmp(&other.1)).map(|(joint, _)| joint)
}

/// A joint in the hand of the user.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grip {
    pub joint: Joint,
    /// From the middle of the joint to the cursor when it was taken. The joint keeps this
    /// distance, so that taking it does not move it.
    pub offset: Vector,
    /// Where it was put last.
    pub place: Vec3,
    /// The limb it is in, or was in last: from where to where it reaches, away from the
    /// viewer. `None` for a joint that has been outside of the model all the time.
    limb: Option<(f32, f32)>,
}

/// What a joint is moved in: the model, and the viewer that looks at it.
pub struct Scene<'a> {
    pub tree: &'a Tree,
    pub subject: Subject,
    pub eye: Eye,
    pub size: Size,
}

impl Scene<'_> {
    /// The line of sight through a point of the viewer: where it starts, its direction, and
    /// how much of every step along it leads away from the viewer.
    fn sight(&self, at: Point) -> (Vec3, Vec3, f32) {
        let (origin, direction) = self.eye.ray(at, self.size);
        (origin, direction, direction.dot(self.eye.forward))
    }

    /// The limbs along a line of sight; see [`limbs`].
    fn limbs(&self, origin: Vec3, direction: Vec3, ahead: f32) -> Vec<(f32, f32)> {
        limbs(&self.tree.crossings(origin, direction), ahead, self.subject.radius)
    }

    /// How far a point is from the viewer, straight ahead.
    fn depth(&self, point: Vec3) -> f32 {
        (point - self.eye.position).dot(self.eye.forward)
    }

    /// How thick the limb around a point inside of the model is, across or upright as the
    /// viewer sees it, whichever is less. `None` where that cannot be told.
    fn thickness(&self, point: Vec3) -> Option<f32> {
        // From outside of the model, through the point.
        let before = 3.0 * self.subject.radius;
        let width = |across: Vec3| {
            let limbs = self.limbs(point - across * before, across, 1.0);
            let around = limbs.into_iter().find(|limb| limb.0 <= before && before <= limb.1)?;
            Some(around.1 - around.0)
        };
        match (width(self.eye.right), width(self.eye.up)) {
            (Some(across), Some(upright)) => Some(across.min(upright)),
            (across, upright) => across.or(upright),
        }
    }

    /// How deep a joint that is `depth` away from the viewer goes into a limb on the line of
    /// sight from `origin`: into its middle. A limb that the viewer looks along has no
    /// middle to speak of; there the joint stays as deep as it is, and only keeps as far
    /// away from both ends as the limb is thick.
    fn settle(
        &self,
        depth: f32,
        limb: (f32, f32),
        origin: Vec3,
        direction: Vec3,
        ahead: f32,
    ) -> f32 {
        let (middle, long) = ((limb.0 + limb.1) / 2.0, limb.1 - limb.0);
        let thick = self.thickness(origin + direction * (middle / ahead));
        let free = thick.map_or(0.0, |thick| (long - thick * ahead).max(0.0) / 2.0);
        depth.clamp(middle - free, middle + free)
    }
}

impl Grip {
    /// Takes the joint that is at `place` with a cursor at `cursor`. `None` for a joint behind
    /// the viewer.
    pub fn new(joint: Joint, place: Vec3, cursor: Point, scene: &Scene<'_>) -> Option<Self> {
        let shown = scene.eye.screen(place, scene.size)?;
        let (origin, direction, ahead) = scene.sight(shown);
        let depth = scene.depth(place);
        let reach = GAP * scene.subject.radius;
        let limbs = scene.limbs(origin, direction, ahead);
        let limb =
            limbs.into_iter().find(|limb| limb.0 - reach <= depth && depth <= limb.1 + reach);
        Some(Self { joint, offset: cursor - shown, place, limb })
    }

    /// Moves the joint with the cursor: into the middle of the limb that is seen there, or
    /// else sideways and up and down as the viewer sees it, without coming nearer or going
    /// further away. `flat` always does the latter.
    ///
    /// A joint that is in a limb stays as deep in the model as that limb is: where the cursor
    /// leaves an arm in front of the body, the joint does not fall through to the body. See
    /// [`Scene::settle`] for limbs that point at the viewer.
    pub fn move_to(&mut self, cursor: Point, flat: bool, scene: &Scene<'_>) {
        let (origin, direction, ahead) = scene.sight(cursor - self.offset);
        if !(ahead > 1e-6) {
            return;
        }
        let mut depth = scene.depth(self.place);
        if !flat {
            let limbs = scene.limbs(origin, direction, ahead);
            if let Some(limb) = nearest(&limbs, depth, self.limb) {
                self.limb = Some(limb);
                depth = scene.settle(depth, limb, origin, direction, ahead);
            }
        }
        let place = origin + direction * (depth / ahead);
        // Out of sight, it would be hard to get back.
        let Subject { centre, radius } = scene.subject;
        let far = (place - centre).length() / (REACH * radius);
        let place = if far > 1.0 { centre + (place - centre) * (1.0 / far) } else { place };
        if place.is_finite() {
            self.place = place;
        }
    }
}

/// The limbs that a line of sight passes through, each from where to where it reaches away
/// from the viewer, the nearest first. `crossings` are those of the line with the surface,
/// `ahead` says how much of every step along the line leads away from the viewer, and `radius`
/// is the size of the model.
///
/// A thin shell alone is no limb; two of them behind each other are the walls of a hollow
/// one, such as a wide sleeve.
pub fn limbs(crossings: &[Crossing], ahead: f32, radius: f32) -> Vec<(f32, f32)> {
    let parts = parts(crossings, GAP * radius);
    let is_thin = |part: &(f32, f32)| part.1 - part.0 < THIN * radius;
    let mut limbs: Vec<(f32, f32)> = parts.iter().copied().filter(|part| !is_thin(part)).collect();
    for pair in parts.windows(2).filter(|pair| pair.iter().all(is_thin)) {
        limbs.push((pair[0].0, pair[1].1));
    }
    limbs.sort_by(|one, other| one.0.total_cmp(&other.0));
    limbs.into_iter().map(|limb| (limb.0 * ahead, limb.1 * ahead)).collect()
}

/// The limb for a joint that is `depth` away from the viewer: the nearest one, and of two
/// that are as near, the one in front. A joint that was in the limb `before` only goes on
/// into limbs that reach as deep as that one did.
pub fn nearest(limbs: &[(f32, f32)], depth: f32, before: Option<(f32, f32)>) -> Option<(f32, f32)> {
    let goes_on =
        |limb: &&(f32, f32)| before.is_none_or(|before| limb.0 <= before.1 && before.0 <= limb.1);
    let away = |limb: &(f32, f32)| (limb.0 - depth).max(depth - limb.1).max(0.0);
    let nearest = limbs
        .iter()
        .filter(goes_on)
        .min_by(|one, other| away(one).total_cmp(&away(other)).then(one.0.total_cmp(&other.0)));
    nearest.copied()
}

/// The stretches of a line of sight that run inside the model, the nearest first. Models
/// are not always closed: a way out belongs to the last way in that has none yet, a way in
/// without a way out is ignored, and so is a way out without a way in. Stretches that overlap
/// or lie within `gap` of each other are one.
fn parts(crossings: &[Crossing], gap: f32) -> Vec<(f32, f32)> {
    let mut entered = Vec::new();
    let mut parts: Vec<(f32, f32)> = Vec::new();
    for crossing in crossings {
        if crossing.enters {
            entered.push(crossing.distance);
        } else if let Some(entered) = entered.pop() {
            parts.push((entered, crossing.distance));
        }
    }
    parts.sort_by(|one, other| one.0.total_cmp(&other.0));
    let mut joined: Vec<(f32, f32)> = Vec::new();
    for part in parts {
        match joined.last_mut() {
            Some(last) if part.0 <= last.1 + gap => last.1 = last.1.max(part.1),
            _ => joined.push(part),
        }
    }
    joined
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(crossings: &[(f32, bool)]) -> Vec<Crossing> {
        let crossing =
            |(distance, enters): &(f32, bool)| Crossing { distance: *distance, enters: *enters };
        crossings.iter().map(crossing).collect()
    }

    /// The middle of the limb that a joint at `depth` goes into, in millimetres.
    fn found(crossings: &[(f32, bool)], depth: f32) -> Option<i32> {
        let limb = nearest(&limbs(&line(crossings), 1.0, 1.0), depth, None)?;
        Some(((limb.0 + limb.1) * 500.0).round() as i32)
    }

    #[test]
    fn the_middle_of_a_limb_lies_between_the_way_in_and_the_way_out() {
        let arm = [(2.0, true), (2.1, false)];
        assert_eq!(found(&arm, 0.0), Some(2050));
        assert_eq!(found(&arm, 9.0), Some(2050));
        assert_eq!(found(&[], 2.0), None);
        // Seen from inside, or through a hole: there is no way in, and so no limb.
        assert_eq!(found(&[(2.1, false)], 2.0), None);
        assert_eq!(found(&[(2.1, true)], 2.0), None);
        // Along a line that leads to the side, the limb is less deep than the line is long
        // in it.
        assert_eq!(limbs(&line(&arm), 0.5, 1.0), [(1.0, 1.05)]);
    }

    #[test]
    fn a_joint_goes_into_the_part_it_is_nearest_to() {
        // An arm in front of the body.
        let both = [(2.0, true), (2.1, false), (2.3, true), (2.7, false)];
        assert_eq!(found(&both, 2.05), Some(2050));
        assert_eq!(found(&both, 2.15), Some(2050));
        assert_eq!(found(&both, 2.5), Some(2500));
        assert_eq!(found(&both, 2.26), Some(2500));
        // In front of everything it goes into the first part, behind everything into the last.
        assert_eq!(found(&both, 0.5), Some(2050));
        assert_eq!(found(&both, 5.0), Some(2500));
    }

    #[test]
    fn a_joint_in_a_limb_does_not_fall_through_to_what_is_behind() {
        let (arm, body) = ((2.0, 2.1), (2.3, 2.7));
        // The cursor has left the arm and only the body is under it.
        assert_eq!(nearest(&[body], 2.05, Some(arm)), None);
        assert_eq!(nearest(&[body], 2.05, None), Some(body));
        // Where the arm goes over into the shoulder, the joint goes along.
        let shoulder = (2.08, 2.4);
        assert_eq!(nearest(&[shoulder], 2.05, Some(arm)), Some(shoulder));
        // Of the arm and the body, a joint of the arm takes the arm, however near the body is.
        assert_eq!(nearest(&[(2.02, 2.1), body], 2.25, Some(arm)), Some((2.02, 2.1)));
    }

    #[test]
    fn shells_and_parts_that_touch_do_not_mislead() {
        // A cape of five millimetres in front of the body: the body it is, wherever the joint
        // was.
        let cape = [(1.8, true), (1.805, false), (2.0, true), (2.4, false)];
        assert_eq!(found(&cape, 1.8), Some(2200));
        // A cape alone is nothing to put a joint into.
        assert_eq!(found(&cape[..2], 1.8), None);
        // A wide sleeve without an arm in it: between its walls.
        let sleeve = [(2.0, true), (2.004, false), (2.2, true), (2.204, false)];
        assert_eq!(found(&sleeve, 2.0), Some(2102));
        // With an arm in it, the arm is as good.
        let filled =
            [(2.0, true), (2.004, false), (2.05, true), (2.15, false), (2.2, true), (2.204, false)];
        assert_eq!(found(&filled, 2.1), Some(2100));
        // Cloth that lies on the body, and a hand that reaches into the body, are one with it.
        let dressed = [(2.0, true), (2.003, false), (2.008, true), (2.3, false)];
        assert_eq!(found(&dressed, 0.0), Some(2150));
        let reaching = [(2.0, true), (2.2, true), (2.25, false), (2.6, false)];
        assert_eq!(found(&reaching, 0.0), Some(2300));
        // A cape with one side only, and the body behind it.
        let open = [(1.8, true), (2.0, true), (2.4, false)];
        assert_eq!(found(&open, 1.8), Some(2200));
        // A way out comes first where the inside of an open shell is seen.
        let inside_out = [(1.8, false), (2.0, true), (2.4, false)];
        assert_eq!(found(&inside_out, 1.8), Some(2200));
    }

    #[test]
    fn the_chosen_joint_is_taken_out_of_a_heap() {
        let mut places = [None; 18];
        places[Joint::Hips as usize] = Some(Point::new(100.0, 100.0));
        places[Joint::LeftHip as usize] = Some(Point::new(108.0, 100.0));
        places[Joint::Head as usize] = Some(Point::new(100.0, 20.0));
        let cursor = Point::new(103.0, 100.0);
        assert_eq!(at(&places, cursor, None), Some(Joint::Hips));
        assert_eq!(at(&places, cursor, Some(Joint::Head)), Some(Joint::Hips));
        assert_eq!(at(&places, cursor, Some(Joint::LeftHip)), Some(Joint::LeftHip));
        // But not from anywhere.
        assert_eq!(at(&places, Point::new(92.0, 100.0), Some(Joint::LeftHip)), Some(Joint::Hips));
        assert_eq!(at(&places, Point::new(100.0, 114.0), None), None);
        assert_eq!(at(&places, Point::new(100.0, 112.0), None), Some(Joint::Hips));
    }

    #[test]
    fn sides_have_their_colours_and_every_joint_a_name() {
        assert_eq!(colour(Joint::LeftKnee), colour(Joint::LeftWrist));
        assert_eq!(colour(Joint::RightKnee), colour(Joint::RightToes));
        assert!(colour(Joint::LeftKnee) != colour(Joint::RightKnee));
        assert!(colour(Joint::Neck) != colour(Joint::RightKnee));
        for joint in Joint::ALL {
            let words = joint.id().replace('_', " ");
            assert_eq!(name(joint).to_lowercase(), words);
        }
    }
}
