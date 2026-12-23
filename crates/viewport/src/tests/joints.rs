//! The joints of a character on top of the viewer: what is drawn, and what the mouse does.

use iced::advanced::mouse::{self, Interaction, ScrollDelta};
use iced::widget::{container, row, space};
use iced::{Element, Event, Point, Size, keyboard, window};
use image::{Rgba, RgbaImage};
use lp_core::rig::{Joint, Joints};

use super::widget::{BACKGROUND, Stage, moved, pressed, released, stage};
use super::{Glb, block, tube};
use crate::math::{Vec3, vec3};
use crate::{Camera, JointEvent, Model, Shading, Side, View, viewport_with_joints};

/// What a page hears from its viewer.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Told {
    Camera(Camera),
    Joint(JointEvent),
}

/// The size of the viewer on the page, which is 100 units wider.
const VIEWER: Size = Size::new(300.0, 300.0);

/// A viewer with joints in the left 300 units of a page of 400 by 300, the way an application
/// uses it: what the viewer reports is what it is given next.
struct Desk {
    stage: Stage,
    model: Model,
    camera: Camera,
    view: View,
    joints: Joints,
    chosen: Option<Joint>,
    /// Where the cursor is.
    cursor: Point,
}

/// An arm that reaches from left to right, 0.2 thick, and half a metre behind it a body:
/// a block of 0.6 by 0.6 that is 0.3 deep.
fn arm_and_body() -> Model {
    let mut glb = Glb::default();
    let body = block([0.6, 0.6, 0.3]).moved([0.0, 0.0, -0.5]);
    glb.mesh("model", &tube(1.6, 0.1, 32).with(&body), None, "");
    glb.model()
}

/// All joints in a row above the model, 0.3 in front of the arm. The hips are on the left
/// of the viewer.
fn in_a_row(joint: Joint) -> [f32; 3] {
    [-0.68 + 0.08 * joint as usize as f32, 0.6, 0.3]
}

impl Desk {
    fn new(backend: &str) -> Option<Self> {
        Some(Self {
            stage: stage(backend, (400.0, 300.0), 1.0)?,
            model: arm_and_body(),
            camera: Camera::default().looking_from(Side::Front),
            view: View { shading: Shading::Colour, grid: false, ..View::default() },
            joints: Joints::new(in_a_row),
            chosen: None,
            cursor: Point::ORIGIN,
        })
    }

    fn page(&self) -> Element<'static, Told> {
        let viewer = viewport_with_joints(
            &self.model,
            self.camera,
            self.view,
            &self.joints,
            self.chosen,
            Told::Camera,
            Told::Joint,
        );
        row![container(viewer).width(VIEWER.width), space().width(100)].into()
    }

    /// Hands an event to the page and does what an application does with the answers.
    fn send(&mut self, event: Event) -> (Vec<Told>, Interaction) {
        let (told, interaction) = self.stage.send(self.page(), &[event], self.cursor);
        for told in &told {
            match told {
                Told::Camera(camera) => self.camera = *camera,
                Told::Joint(JointEvent::Choose(joint)) => self.chosen = *joint,
                Told::Joint(JointEvent::Place(joint, place)) => self.joints.set(*joint, *place),
            }
        }
        let _ = self.stage.frame(self.page());
        (told, interaction)
    }

    /// The page as it looks when nothing moves any more.
    fn settled(&mut self) -> RgbaImage {
        let page = self.page();
        let _ = self.stage.frame(page);
        let Self { stage, model, camera, view, joints, chosen, .. } = self;
        stage.settled(|| -> Element<'static, Told> {
            let viewer = viewport_with_joints(
                model,
                *camera,
                *view,
                joints,
                *chosen,
                Told::Camera,
                Told::Joint,
            );
            row![container(viewer).width(VIEWER.width), space().width(100)].into()
        })
    }

    fn move_to(&mut self, to: Point) -> (Vec<Told>, Interaction) {
        self.cursor = to;
        self.send(moved(to))
    }

    fn press(&mut self) -> (Vec<Told>, Interaction) {
        self.send(pressed(mouse::Button::Left))
    }

    fn release(&mut self) -> (Vec<Told>, Interaction) {
        self.send(released(mouse::Button::Left))
    }

    /// Where a point of the model is on the page.
    fn seen(&self, point: Vec3) -> Point {
        self.camera.on_screen(&self.model, 0, point.array(), VIEWER).unwrap()
    }

    fn on_page(&self, joint: Joint) -> Point {
        self.seen(self.joints.get(joint).into())
    }

    fn place(&self, joint: Joint) -> Vec3 {
        self.joints.get(joint).into()
    }

    /// Takes a joint and carries it to where a point of the model is seen. Returns where the
    /// joint ends up.
    fn drag(&mut self, joint: Joint, to: Vec3) -> Vec3 {
        self.move_to(self.on_page(joint));
        self.press();
        self.move_to(self.seen(to));
        self.release();
        self.place(joint)
    }
}

fn close(a: Vec3, b: Vec3, by: f32) -> bool {
    (a - b).length() < by
}

/// The point at which the line of sight through a point of the model is `z` in front of the
/// origin.
fn in_line(desk: &Desk, through: Vec3, z: f32) -> Vec3 {
    let ray = desk.camera.ray(&desk.model, 0, desk.seen(through), VIEWER);
    let (origin, direction) = (Vec3::from(ray.origin), Vec3::from(ray.direction));
    origin + direction * ((z - origin.z) / direction.z)
}

#[test]
fn a_joint_is_taken_by_pressing_on_or_near_it() {
    let Some(mut desk) = Desk::new("tiny-skia") else { return };
    let start = desk.camera;
    let elbow = desk.on_page(Joint::LeftElbow);
    // Over nothing the cursor is that of the camera, on a joint it points.
    assert_eq!(desk.move_to(Point::new(150.0, 250.0)), (vec![], Interaction::Grab));
    assert_eq!(desk.move_to(elbow).1, Interaction::Pointer);
    assert_eq!(desk.move_to(elbow + iced::Vector::new(0.0, 9.0)).1, Interaction::Pointer);
    assert_eq!(desk.move_to(elbow + iced::Vector::new(0.0, 20.0)).1, Interaction::Grab);
    assert_eq!(desk.move_to(Point::new(350.0, 150.0)).1, Interaction::None);

    // Pressing chooses and holds it, without moving it. Letting go leaves it where it is.
    desk.move_to(elbow + iced::Vector::new(4.0, 5.0));
    let before = desk.joints;
    let (told, interaction) = desk.press();
    assert_eq!(told, [Told::Joint(JointEvent::Choose(Some(Joint::LeftElbow)))]);
    assert_eq!(interaction, Interaction::Grabbing);
    assert_eq!(desk.release(), (vec![], Interaction::Pointer));
    assert_eq!((desk.joints, desk.camera), (before, start));

    // Between two joints, the nearer one is taken, unless the other is the chosen one.
    let (wrist, between) = (desk.on_page(Joint::LeftWrist), 0.4);
    let nearer_to_wrist = Point::new(elbow.x + (wrist.x - elbow.x) * (1.0 - between), elbow.y);
    desk.move_to(nearer_to_wrist);
    assert_eq!(desk.press().0, [Told::Joint(JointEvent::Choose(Some(Joint::LeftElbow)))]);
    desk.release();
    desk.chosen = None;
    assert_eq!(desk.press().0, [Told::Joint(JointEvent::Choose(Some(Joint::LeftWrist)))]);
    desk.release();
}

#[test]
fn a_joint_that_is_dragged_over_a_limb_ends_in_its_middle() {
    let Some(mut desk) = Desk::new("tiny-skia") else { return };
    let start = desk.camera;
    // Carried down over the arm: wherever it was, it now is in the middle of the arm, where
    // the cursor points.
    let over_arm = vec3(-0.5, 0.03, 0.0);
    desk.move_to(desk.on_page(Joint::LeftElbow));
    desk.press();
    let (told, interaction) = desk.move_to(desk.seen(over_arm));
    let wanted = in_line(&desk, over_arm, 0.0);
    let [Told::Joint(JointEvent::Place(Joint::LeftElbow, place))] = told[..] else {
        panic!("{told:?}");
    };
    assert_eq!(interaction, Interaction::Grabbing);
    assert!(close(place.into(), wanted, 0.004), "{place:?} and {wanted:?}");
    assert_eq!(desk.place(Joint::LeftElbow), place.into());

    // On along the arm, it stays in the middle. Only this joint moves, and not the camera.
    let (mut last, mut steps) = (Vec3::from(place), 0);
    for step in 1..=30 {
        let over = vec3(-0.5 + 0.03 * step as f32, 0.03 + 0.002 * step as f32, 0.0);
        desk.move_to(desk.seen(over));
        let now = desk.place(Joint::LeftElbow);
        assert!(now.z.abs() < 0.004 && (now - last).length() < 0.05, "{now:?} after {last:?}");
        steps += usize::from(now != last);
        last = now;
    }
    assert!(steps > 25 && last.x > 0.35, "{steps} steps to {last:?}");
    desk.release();
    assert_eq!(desk.camera, start);
    for joint in Joint::ALL.into_iter().filter(|joint| *joint != Joint::LeftElbow) {
        assert_eq!(desk.joints.get(joint), in_a_row(joint));
    }
}

#[test]
fn a_joint_in_the_arm_stays_as_deep_as_the_arm_in_front_of_the_body() {
    let Some(mut desk) = Desk::new("tiny-skia") else { return };
    // Into the arm where the body is behind it: the arm is nearer to where the joint was.
    let in_arm = desk.drag(Joint::Neck, vec3(0.1, 0.0, 0.0));
    assert!(close(in_arm, in_line(&desk, vec3(0.1, 0.0, 0.0), 0.0), 0.004), "{in_arm:?}");

    // Off the arm, with only the body under the cursor: it does not fall through to the body
    // half a metre behind, but moves up and down as the viewer sees it. Pixel by pixel across
    // the edge of the arm, it never leaps.
    desk.move_to(desk.on_page(Joint::Neck));
    desk.press();
    let mut last = in_arm;
    for step in 1..=40 {
        let over = vec3(0.1, 0.005 * step as f32, 0.0);
        desk.move_to(desk.seen(over));
        let now = desk.place(Joint::Neck);
        assert!(now.z.abs() < 0.004 && (now - last).length() < 0.02, "{now:?} after {last:?}");
        last = now;
    }
    assert!(close(last, vec3(0.1, 0.2, 0.0), 0.01), "{last:?}");
    // And past the body, over nothing.
    desk.move_to(desk.seen(vec3(0.1, 0.45, 0.0)));
    let outside = desk.place(Joint::Neck);
    assert!(close(outside, vec3(0.1, 0.45, 0.0), 0.01), "{outside:?}");
    desk.release();

    // A joint that is in nothing goes into what the cursor finds: here the body.
    let in_body = desk.drag(Joint::Neck, vec3(0.1, 0.2, 0.0));
    let wanted = in_line(&desk, vec3(0.1, 0.2, 0.0), -0.5);
    assert!(close(in_body, wanted, 0.004), "{in_body:?} and {wanted:?}");
    // From the body it does not come forward into the arm either.
    let still = desk.drag(Joint::Neck, vec3(0.1, 0.0, 0.0));
    assert!((still.z + 0.5).abs() < 0.004, "{still:?}");
}

#[test]
fn a_joint_in_a_limb_that_points_at_the_viewer_keeps_its_depth() {
    let Some(mut desk) = Desk::new("tiny-skia") else { return };
    desk.camera = Camera::default().looking_from(Side::Left);
    // The wrist is in the arm, far from its middle. Seen along the arm, there is no telling
    // where along it the wrist belongs, so it stays where it is, however the cursor moves.
    desk.joints.set(Joint::LeftWrist, [0.6, 0.0, 0.0]);
    desk.move_to(desk.on_page(Joint::LeftWrist));
    desk.press();
    let from = desk.cursor;
    for step in 1..=6 {
        desk.move_to(from + iced::Vector::new(step as f32, step as f32 * 0.5));
        let now = desk.place(Joint::LeftWrist);
        assert!((now.x - 0.6).abs() < 0.004 && now != vec3(0.6, 0.0, 0.0), "{now:?}");
    }
    desk.release();
    // Off the arm and on again from beside it: still as deep.
    let back = desk.drag(Joint::LeftWrist, vec3(0.6, 0.3, 0.2));
    assert!((back.x - 0.6).abs() < 0.004 && back.y > 0.25, "{back:?}");
    let again = desk.drag(Joint::LeftWrist, vec3(0.6, 0.0, 0.0));
    assert!(close(again, vec3(0.6, 0.0, 0.0), 0.01), "{again:?}");

    // A joint from in front of the end of the arm, or from behind its other end, goes about
    // as deep into it as the arm is thick: half of 0.2 from the end at 0.8.
    for beyond in [1.2_f32, -1.2] {
        desk.joints.set(Joint::Head, [beyond, 0.3, 0.0]);
        let inside = desk.drag(Joint::Head, vec3(beyond, 0.0, 0.0));
        let deep = 0.8 - inside.x * beyond.signum();
        assert!((0.05..0.15).contains(&deep), "{inside:?}");
    }
}

#[test]
fn with_control_a_joint_keeps_its_distance_to_the_viewer() {
    let Some(mut desk) = Desk::new("tiny-skia") else { return };
    let control = |held: bool| {
        let modifiers = if held { keyboard::Modifiers::CTRL } else { keyboard::Modifiers::empty() };
        Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers))
    };
    desk.send(control(true));
    let over_arm = vec3(0.3, 0.02, 0.0);
    desk.move_to(desk.on_page(Joint::Head));
    desk.press();
    desk.move_to(desk.seen(over_arm));
    let flat = desk.place(Joint::Head);
    assert!(close(flat, in_line(&desk, over_arm, 0.3), 0.002), "{flat:?}");
    // Letting go of the key puts it into the arm at once, and pressing it again back out.
    let (told, _) = desk.send(control(false));
    assert!(matches!(told[..], [Told::Joint(JointEvent::Place(Joint::Head, _))]), "{told:?}");
    assert!(desk.place(Joint::Head).z.abs() < 0.004);
    desk.release();

    // Without anything under the cursor it is the same with and without the key.
    let free = desk.drag(Joint::Chest, vec3(0.5, 0.8, 0.0));
    assert!(close(free, in_line(&desk, vec3(0.5, 0.8, 0.0), 0.3), 0.002), "{free:?}");
    // The joint keeps the distance at which it was taken to the cursor: taken at its rim and
    // carried by ten pixels, it has moved by ten pixels.
    let from = desk.on_page(Joint::Hips);
    desk.move_to(from + iced::Vector::new(6.0, -3.0));
    desk.press();
    desk.move_to(from + iced::Vector::new(16.0, -3.0));
    desk.release();
    let to = desk.on_page(Joint::Hips);
    assert!((to.x - from.x - 10.0).abs() < 0.05 && (to.y - from.y).abs() < 0.05, "{to:?}");
}

#[test]
fn the_camera_still_works_next_to_joints() {
    let Some(mut desk) = Desk::new("tiny-skia") else { return };
    let start = desk.camera;
    let free = Point::new(150.0, 250.0);
    // Dragging next to all joints turns, and tells nothing about joints.
    desk.move_to(free);
    assert_eq!(desk.press(), (vec![], Interaction::Grabbing));
    let (told, interaction) = desk.move_to(Point::new(180.0, 250.0));
    assert!(matches!(told[..], [Told::Camera(_)]) && interaction == Interaction::Grabbing);
    assert!(desk.camera.yaw != start.yaw);
    // The joints turn with the model and are found where they are seen now.
    let seen = desk.on_page(Joint::RightAnkle);
    assert_eq!(desk.release(), (vec![], Interaction::Grab));
    assert_eq!(desk.move_to(seen).1, Interaction::Pointer);

    // A click next to all joints lets go of the chosen one. A drag does not.
    desk.chosen = Some(Joint::Head);
    desk.move_to(free);
    desk.press();
    assert_eq!(desk.release().0, [Told::Joint(JointEvent::Choose(None))]);
    desk.chosen = Some(Joint::Head);
    desk.press();
    desk.move_to(Point::new(140.0, 260.0));
    desk.move_to(free);
    assert_eq!(desk.release().0, []);
    assert_eq!(desk.chosen, Some(Joint::Head));

    // The wheel zooms, also while a joint is in the hand, and the joint stays in the hand.
    let wheel =
        Event::Mouse(mouse::Event::WheelScrolled { delta: ScrollDelta::Lines { x: 0.0, y: 1.0 } });
    let before = desk.camera;
    desk.move_to(desk.on_page(Joint::Head));
    desk.press();
    let (told, interaction) = desk.send(wheel);
    assert!(matches!(told[..], [Told::Camera(_)]) && interaction == Interaction::Grabbing);
    assert!(desk.camera.distance < before.distance);
    let (told, _) = desk.move_to(desk.cursor + iced::Vector::new(5.0, 0.0));
    assert!(matches!(told[..], [Told::Joint(JointEvent::Place(Joint::Head, _))]), "{told:?}");
    desk.release();

    // The right button moves the camera even on a joint, and so does the left one with Shift.
    let before = (desk.camera, desk.joints);
    desk.move_to(desk.on_page(Joint::Head));
    assert_eq!(desk.send(pressed(mouse::Button::Right)), (vec![], Interaction::Move));
    let (told, _) = desk.move_to(desk.cursor + iced::Vector::new(9.0, 4.0));
    assert!(matches!(told[..], [Told::Camera(_)]), "{told:?}");
    desk.send(released(mouse::Button::Right));
    assert!(desk.camera.offset != before.0.offset && desk.joints == before.1);
    desk.send(Event::Keyboard(keyboard::Event::ModifiersChanged(keyboard::Modifiers::SHIFT)));
    desk.move_to(desk.on_page(Joint::Head));
    assert_eq!(desk.press(), (vec![], Interaction::Move));
    desk.release();
    desk.send(Event::Keyboard(keyboard::Event::ModifiersChanged(keyboard::Modifiers::empty())));

    // A double click next to the joints fits the model, one on a joint does not.
    desk.camera = desk.camera.zoomed(2.0);
    let zoomed = desk.camera;
    desk.move_to(desk.on_page(Joint::Head));
    for _ in 0..2 {
        desk.press();
        desk.release();
    }
    assert_eq!(desk.camera, zoomed);
    desk.move_to(Point::new(150.0, 280.0));
    desk.press();
    desk.release();
    assert_eq!(desk.press().0, [Told::Camera(zoomed.fitted())]);
    desk.release();

    // A window that loses the keyboard never hears of the button being let go.
    desk.move_to(desk.on_page(Joint::Head));
    desk.press();
    desk.send(Event::Window(window::Event::Unfocused));
    assert_eq!(desk.move_to(desk.cursor + iced::Vector::new(30.0, 0.0)).0, []);

    // The flat view shows no joints and takes none.
    desk.view.shading = Shading::Uv;
    desk.move_to(Point::new(150.0, 150.0));
    desk.move_to(desk.on_page(Joint::Head));
    assert_eq!(desk.press(), (vec![], Interaction::Grabbing));
    assert!(matches!(desk.move_to(Point::new(160.0, 150.0)).0[..], [Told::Camera(_)]));
}

fn is_background(pixel: &Rgba<u8>) -> bool {
    pixel.0[..3] == BACKGROUND
}

/// How many pixels around a point of the page have nearly the given colour.
fn coloured(page: &RgbaImage, around: Point, reach: i32, colour: [u8; 3]) -> usize {
    let mut found = 0;
    for y in -reach..=reach {
        for x in -reach..=reach {
            let pixel = page.get_pixel((around.x as i32 + x) as u32, (around.y as i32 + y) as u32);
            found += usize::from((0..3).all(|at| pixel.0[at].abs_diff(colour[at]) < 60));
        }
    }
    found
}

#[test]
fn joints_are_drawn_over_the_model_with_their_names() {
    let Some(mut desk) = Desk::new("wgpu") else { return };
    // One joint in the middle of the body, where the surface hides it.
    desk.joints.set(Joint::Hips, [0.0, -0.15, -0.5]);
    desk.joints.set(Joint::LeftHip, [0.2, -0.15, -0.5]);
    let page = desk.settled();
    let (amber, blue, white) = ([0xff, 0xb4, 0x54], [0x5c, 0xc8, 0xff], [0xf2, 0xf2, 0xf2]);
    let on_model = [Joint::Hips, Joint::LeftHip];
    for (joint, colour) in [
        (Joint::Hips, white),
        (Joint::LeftHip, amber),
        (Joint::LeftWrist, amber),
        (Joint::RightKnee, blue),
        (Joint::Head, white),
    ] {
        let at = desk.on_page(joint);
        let ring = coloured(&page, at, 7, colour);
        assert!((20..130).contains(&ring), "{joint:?}: {ring} pixels");
        // A dark border keeps the ring apart from a model of its own colour.
        let border = coloured(&page, at, 8, [90, 90, 90]);
        assert!(border > 30 || !on_model.contains(&joint), "{joint:?}: {border}");
    }
    // Between a joint and the one it hangs on runs a line in its colour.
    let between = |desk: &Desk, one: Joint, other: Joint| {
        let (one, other) = (desk.on_page(one), desk.on_page(other));
        Point::new((one.x + other.x) / 2.0, (one.y + other.y) / 2.0)
    };
    let line = coloured(&page, between(&desk, Joint::LeftElbow, Joint::LeftWrist), 2, amber);
    assert!((4..=15).contains(&line), "{line}");
    assert_eq!(coloured(&page, between(&desk, Joint::Chest, Joint::LeftHip), 2, amber), 0);
    // The chosen joint and the one under the cursor are larger, and have their names beside
    // them: light letters on plates with a grey border.
    let count = |page: &RgbaImage, colour: [u8; 3], within: u8| {
        let is_near =
            |pixel: &&Rgba<u8>| (0..3).all(|at| pixel.0[at].abs_diff(colour[at]) < within);
        page.pixels().filter(is_near).count()
    };
    let before = (count(&page, [0x4c; 3], 6), count(&page, [0xed; 3], 30));
    let active = [(Joint::RightKnee, blue), (Joint::LeftWrist, amber)];
    let small = active.map(|(joint, colour)| coloured(&page, desk.on_page(joint), 10, colour));
    desk.chosen = Some(Joint::RightKnee);
    desk.move_to(desk.on_page(Joint::LeftWrist));
    let page = desk.settled();
    let large = active.map(|(joint, colour)| coloured(&page, desk.on_page(joint), 10, colour));
    assert!(large[0] > small[0] + 30 && large[1] > small[1] + 30, "{small:?} and {large:?}");
    let after = (count(&page, [0x4c; 3], 6), count(&page, [0xed; 3], 30));
    assert!(after.0 > before.0 + 200, "{before:?} and {after:?}");
    assert!(after.1 > before.1 + 60, "{before:?} and {after:?}");
    // Next to the viewer nothing is drawn.
    assert!((300..400).all(|x| (0..300).all(|y| is_background(page.get_pixel(x, y)))));
}

/// Not a check: draws the viewer with joints into the folder that `LP_SHOW` names, to look
/// at. `LP_MODEL` names a character and `LP_JOINTS` its joints, as `Joints::to_text` writes
/// them.
#[test]
#[ignore = "pictures to look at, made by hand"]
fn show_joints() {
    let Some(folder) = std::env::var_os("LP_SHOW") else { return };
    let folder = std::path::Path::new(&folder);
    let (Some(model), Ok(joints)) = (std::env::var_os("LP_MODEL"), std::env::var("LP_JOINTS"))
    else {
        return;
    };
    let name = std::env::var("LP_NAME").unwrap_or_else(|_| "joints".into());
    let model = Model::load(std::path::Path::new(&model)).unwrap();
    let joints = Joints::from_text(&joints).expect("the joints should be complete");
    for scale in [1.0, 2.0] {
        let Some(mut stage) = stage("wgpu", (560.0, 640.0), scale) else { return };
        let views = [
            ("front", Side::Front, Shading::Lit, Some(Joint::LeftElbow), Joint::RightKnee),
            ("corner", Side::Corner, Shading::Lit, Some(Joint::Chest), Joint::LeftWrist),
            ("clay", Side::Front, Shading::Clay, None, Joint::Head),
            ("side", Side::Left, Shading::Colour, Some(Joint::LeftHip), Joint::LeftAnkle),
        ];
        for (view_name, side, shading, chosen, hovered) in views {
            let camera = Camera::default().looking_from(side);
            let view = View { shading, ..View::default() };
            let page = || -> Element<'_, Told> {
                viewport_with_joints(
                    &model,
                    camera,
                    view,
                    &joints,
                    chosen,
                    Told::Camera,
                    Told::Joint,
                )
            };
            let at = camera.on_screen(&model, 0, joints.get(hovered), stage.size).unwrap();
            let _ = stage.send(page(), &[moved(at)], at);
            let picture = stage.settled(page);
            picture.save(folder.join(format!("{name}_{view_name}_{scale}.png"))).unwrap();
        }
    }
}

/// Not a check: says for a character (`LP_MODEL`, `LP_JOINTS`) how far every joint moves when
/// it is taken and carried by one pixel, seen from the front, the side and a corner. Joints
/// that were placed well by hand should hardly move.
#[test]
#[ignore = "a measurement, run by hand"]
fn measure_where_joints_go() {
    let (Some(model), Ok(joints)) = (std::env::var_os("LP_MODEL"), std::env::var("LP_JOINTS"))
    else {
        return;
    };
    let model = Model::load(std::path::Path::new(&model)).unwrap();
    let joints = Joints::from_text(&joints).expect("the joints should be complete");
    let size = Size::new(560.0, 640.0);
    let started = std::time::Instant::now();
    let tree = model.0.tree(0);
    println!("sorted the triangles in {:?}", started.elapsed());
    for side in [Side::Front, Side::Left, Side::Corner] {
        let subject = model.0.stand(0).subject;
        let eye = Camera::default().looking_from(side).eye(subject, size);
        let scene = crate::joints::Scene { tree, subject, eye, size };
        let mut line = format!("{side:?}:");
        let started = std::time::Instant::now();
        for joint in Joint::ALL {
            let place = Vec3::from(joints.get(joint));
            let shown = eye.screen(place, size).unwrap();
            let mut grip = crate::joints::Grip::new(joint, place, shown, &scene).unwrap();
            grip.move_to(shown + iced::Vector::new(1.0, 0.0), false, &scene);
            let moved = ((grip.place - place).length() * 1000.0).round();
            line += &format!(" {} {moved}", joint.id());
        }
        println!("{line} (millimetres, {:?} for all)", started.elapsed());
    }
}
