//! Tests with figures made of simple bodies, whose joints are known.

use lp_core::rig::{Joint, Joints};

use super::{Guess, guess};
use crate::math::{Vec3, vec3};

/// A ball that is drawn out from `a` to `b`, with its radius at both ends.
fn limb(corners: &mut Vec<Vec3>, a: Vec3, b: Vec3, radii: [f32; 2]) {
    const AROUND: usize = 16;
    const ALONG: usize = 12;
    let axis = (b - a).direction().unwrap_or(Vec3::UP);
    let other = if axis.x.abs() < 0.8 { vec3(1.0, 0.0, 0.0) } else { vec3(0.0, 0.0, 1.0) };
    let u = axis.cross(other).direction().unwrap();
    let v = axis.cross(u);
    let point = |ring: usize, step: usize| {
        let down = std::f32::consts::PI * ring as f32 / ALONG as f32;
        let turn = std::f32::consts::TAU * (step % AROUND) as f32 / AROUND as f32;
        let (centre, radius) = if ring <= ALONG / 2 { (a, radii[0]) } else { (b, radii[1]) };
        let across = (u * turn.cos() + v * turn.sin()) * (down.sin() * radius);
        centre + across - axis * (down.cos() * radius)
    };
    for ring in 0..ALONG {
        for step in 0..AROUND {
            let [p, q] = [point(ring, step), point(ring, step + 1)];
            let [r, s] = [point(ring + 1, step), point(ring + 1, step + 1)];
            corners.extend([p, r, q, q, r, s]);
        }
    }
}

/// The joints of a person of 1.8 metres whose arms hang down by some degrees, the left and the
/// right one.
fn person(degrees: [f32; 2]) -> Joints {
    Joints::new(|joint| {
        let left = joint.id().starts_with("left") || joint.mirrored().is_none();
        let side = if left { 1.0 } else { -1.0 };
        let (sin, cos) = degrees[usize::from(!left)].to_radians().sin_cos();
        let arm = |far: f32| [side * (0.18 + far * cos), 1.46 - far * sin, 0.0];
        match if left { joint } else { joint.mirrored().unwrap() } {
            Joint::Hips => [0.0, 0.94, 0.0],
            Joint::Chest => [0.0, 1.32, 0.0],
            Joint::Neck => [0.0, 1.5, 0.0],
            Joint::Head => [0.0, 1.59, 0.0],
            Joint::LeftShoulder => arm(0.0),
            Joint::LeftElbow => arm(0.29),
            Joint::LeftWrist => arm(0.55),
            Joint::LeftHip => [side * 0.095, 0.88, 0.0],
            Joint::LeftKnee => [side * 0.12, 0.49, 0.01],
            Joint::LeftAnkle => [side * 0.14, 0.09, -0.01],
            _ => [side * 0.155, 0.03, 0.13],
        }
    })
}

fn figure(joints: &Joints) -> Vec<Vec3> {
    let mut corners = Vec::new();
    let at = |joint: Joint| Vec3::from(joints.get(joint));
    let c = &mut corners;
    limb(c, vec3(-0.06, 0.96, 0.0), vec3(0.06, 0.96, 0.0), [0.12, 0.12]);
    limb(c, vec3(0.0, 0.98, 0.0), vec3(0.0, 1.34, 0.0), [0.13, 0.15]);
    limb(c, vec3(-0.12, 1.44, 0.0), vec3(0.12, 1.44, 0.0), [0.08, 0.08]);
    limb(c, vec3(0.0, 1.45, 0.0), vec3(0.0, 1.62, 0.0), [0.055, 0.055]);
    limb(c, vec3(0.0, 1.66, 0.02), vec3(0.0, 1.69, 0.02), [0.09, 0.11]);
    for [shoulder, elbow, wrist, hip, knee, ankle, toes] in [
        [4, 5, 6, 7, 8, 9, 10].map(|index| at(Joint::ALL[index])),
        [11, 12, 13, 14, 15, 16, 17].map(|index| at(Joint::ALL[index])),
    ] {
        limb(c, shoulder, elbow, [0.065, 0.05]);
        limb(c, elbow, wrist, [0.05, 0.035]);
        let hand = (wrist - elbow).direction().unwrap() * 0.13;
        limb(c, wrist, wrist + hand, [0.035, 0.03]);
        limb(c, hip, knee, [0.09, 0.06]);
        limb(c, knee, ankle, [0.06, 0.045]);
        limb(c, vec3(ankle.x, 0.04, ankle.z - 0.03), vec3(toes.x, 0.03, toes.z), [0.04, 0.03]);
    }
    corners
}

/// Per cent of the height between the guess and the truth, for the joint that is worst.
fn worst(guess: &Guess, truth: impl Fn(Joint) -> Vec3, tall: f32) -> (f32, Joint) {
    let far = |joint: Joint| (Vec3::from(guess.joints.get(joint)) - truth(joint)).length();
    let all = Joint::ALL.map(|joint| (far(joint) / tall * 100.0, joint));
    all.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap()
}

fn assert_found(degrees: [f32; 2], by: impl Fn(Vec3) -> Vec3, tall: f32) {
    let truth = person(degrees);
    let corners: Vec<Vec3> = figure(&truth).into_iter().map(&by).collect();
    let guess = guess(&corners).expect("a figure has a volume");
    let (far, joint) = worst(&guess, |joint| by(Vec3::from(truth.get(joint))), tall);
    assert!(guess.sure && far < 5.0, "{degrees:?}: {joint:?} is {far:.1} % off, {guess:?}");
}

#[test]
fn joints_are_found_whether_arms_are_stretched_or_lowered() {
    for degrees in [0.0, 25.0, 45.0, 55.0] {
        assert_found([degrees; 2], |place| place, 1.8);
    }
}

#[test]
fn size_and_place_do_not_matter() {
    assert_found([0.0; 2], |place| place * 100.0, 180.0);
    assert_found([40.0; 2], |place| (place + vec3(5.0, -2.0, 7.0)) * 0.01, 0.018);
}

#[test]
fn both_sides_may_differ() {
    assert_found([10.0, 35.0], |place| place, 1.8);
}

#[test]
fn sides_are_not_mixed_up() {
    let guess = guess(&figure(&person([0.0; 2]))).unwrap();
    for joint in Joint::ALL.into_iter().filter(|joint| joint.mirrored().is_some()) {
        let left = joint.id().starts_with("left");
        assert_eq!(guess.joints.get(joint)[0] > 0.0, left, "{joint:?}");
    }
}

fn is_unsure(corners: &[Vec3]) {
    let guess = guess(corners).unwrap();
    assert!(!guess.sure, "{guess:?}");
    let (low, high) =
        corners.iter().fold((corners[0], corners[0]), |(low, high), c| (low.min(*c), high.max(*c)));
    for joint in Joint::ALL {
        let place = Vec3::from(guess.joints.get(joint));
        let slack = (high.y - low.y) * 0.1;
        assert!(place.is_finite() && place.y >= low.y - slack && place.y <= high.y + slack);
    }
}

fn block(size: Vec3) -> Vec<Vec3> {
    let shape = crate::tests::block(size.array());
    shape.triangles.iter().map(|index| shape.positions[*index as usize].into()).collect()
}

#[test]
fn things_that_are_no_person_are_not_sure() {
    is_unsure(&block(vec3(0.6, 1.8, 0.4)));
    is_unsure(&block(vec3(1.0, 0.5, 0.8)));
    let ball = crate::tests::ball(12);
    let ball: Vec<Vec3> =
        ball.triangles.iter().map(|index| ball.positions[*index as usize].into()).collect();
    is_unsure(&ball);
}

#[test]
fn a_robe_hides_the_legs_but_not_the_arms() {
    let truth = person([0.0; 2]);
    let mut corners = figure(&truth);
    for step in 0..10 {
        let up = |step: i32| 0.02 + step as f32 * 0.1;
        let wide = |step: i32| 0.36 - step as f32 * 0.02;
        limb(
            &mut corners,
            vec3(0.0, up(step) + wide(step), 0.0),
            vec3(0.0, up(step) + wide(step) + 0.02, 0.0),
            [wide(step); 2],
        );
    }
    let guess = guess(&corners).unwrap();
    assert!(!guess.sure);
    let (far, joint) = worst(&guess, |joint| truth.get(joint).into(), 1.8);
    assert!(far < 7.0, "{joint:?} is {far:.1} % off");
}

#[test]
fn a_cone_is_not_sure() {
    let mut corners = Vec::new();
    let ring = |step: usize| {
        let turn = std::f32::consts::TAU * (step % 40) as f32 / 40.0;
        vec3(turn.cos() * 0.5, 0.0, turn.sin() * 0.5)
    };
    for step in 0..40 {
        corners.extend([ring(step), ring(step + 1), vec3(0.0, 1.8, 0.0)]);
        corners.extend([ring(step + 1), ring(step), Vec3::ZERO]);
    }
    is_unsure(&corners);
}

#[test]
fn nonsense_is_survived() {
    let one = vec3(1.0, 1.0, 1.0);
    let nan = vec3(f32::NAN, 0.0, f32::INFINITY);
    let flat = [vec3(0.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0)];
    for nothing in [&[][..], &[one], &[one; 9], &[nan; 3], &flat] {
        assert!(guess(nothing).is_none());
    }
    // Pieces in all sizes that have nothing to do with each other.
    let mut seed = 7u32;
    let mut random = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
    };
    for (scale, stretch) in [
        (1e-6, vec3(1.0, 1.0, 1.0)),
        (1.0, vec3(1.0, 0.01, 1.0)),
        (1e18, vec3(0.01, 1.0, 0.01)),
        (3e38, vec3(0.3, 1.0, 0.3)),
    ] {
        let mut place =
            || vec3(random() * stretch.x, random() * stretch.y, random() * stretch.z) * scale;
        let soup: Vec<Vec3> = (0..90).map(|_| place()).chain([nan]).collect();
        let guess = guess(&soup).expect("a soup has a volume");
        let all = Joint::ALL.map(|joint| Vec3::from(guess.joints.get(joint)));
        assert!(all.iter().all(|place| place.is_finite()), "{scale} {stretch:?}");
    }
}

#[test]
fn the_same_model_gives_the_same_joints() {
    let corners = figure(&person([30.0; 2]));
    assert_eq!(guess(&corners), guess(&corners));
}

#[test]
fn hanging_arms_are_not_sure_but_close() {
    let truth = person([88.0; 2]);
    let guess = guess(&figure(&truth)).unwrap();
    assert!(!guess.sure);
    let (far, joint) = worst(&guess, |joint| truth.get(joint).into(), 1.8);
    assert!(far < 7.0, "{joint:?} is {far:.1} % off");
}
