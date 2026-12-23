//! Where the user looks from, and the way between the screen and the world.
//!
//! A [`Camera`] knows nothing about the model: it holds angles, a distance where 1 shows the whole
//! model, and an offset in model sizes. [`Camera::eye`] places it around a model for a viewer of
//! a given size; the resulting [`Eye`] turns points on the screen into rays and back.

use iced::{Point, Size, Vector};

use crate::math::{Mat4, Vec3, vec3};
use crate::{Body, Model};

/// The full upright angle of view. Narrow, as for a product photo, so that shapes are not bent.
const FIELD_OF_VIEW: f32 = 0.6;
/// Space around a fitted model, as a factor of its size.
const MARGIN: f32 = 1.06;
/// Degrees per logical pixel of dragging.
const TURN: f32 = 0.4;
/// How much closer one step of the wheel moves.
const ZOOM: f32 = 0.88;
/// The distance that shows a person of any build with raised arms.
const ROOM: f32 = 1.3;
/// Limits for the distance, where 1 shows the whole model. Closer and the viewer would end up
/// inside most models; further and the model becomes a dot.
const DISTANCE: (f32, f32) = (0.08, 4.0);
/// How far the point the camera turns around may leave the middle, in model radii. Keeps a
/// part of the model in sight.
const REACH: f32 = 1.2;
/// The part of the viewer that the texture fills in the flat view at distance 1.
const FLAT_FILL: f32 = 0.9;

/// Where the user looks from. In [`crate::Shading::Uv`] only the flat position and the distance
/// count.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Degrees around the upright axis. 0 looks at the front, 90 at the right side.
    pub(crate) yaw: f32,
    /// Degrees above the ground, from -90 to 90.
    pub(crate) pitch: f32,
    /// 1 shows the whole model, smaller values are closer. Shared with the flat view.
    pub(crate) distance: f32,
    /// The point the camera turns around, from the middle of the model, in model radii.
    pub(crate) offset: [f32; 3],
    /// The middle of the flat view, from the middle of the texture, in texture sizes.
    pub(crate) flat: [f32; 2],
}

impl Default for Camera {
    fn default() -> Self {
        Self { yaw: 0.0, pitch: 0.0, distance: 1.0, offset: [0.0; 3], flat: [0.0; 2] }
            .looking_from(Side::Corner)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    /// Three-quarter view from slightly above. The default.
    Corner,
}

/// A ball around the model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Subject {
    pub centre: Vec3,
    pub radius: f32,
}

/// A line of sight in the space of the model, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    pub origin: [f32; 3],
    /// Of length one.
    pub direction: [f32; 3],
}

impl Camera {
    /// A good first look at a body of a material. The ground is flat and wide, so it is seen from
    /// further above and from so close that it fills most of the viewer.
    pub fn at_body(body: Body) -> Self {
        match body {
            Body::Ball | Body::Block => Self::default(),
            Body::Ground => Self { yaw: 24.0, pitch: 38.0, distance: 0.54, ..Self::default() },
        }
    }

    /// Sides are named as the viewer sees them when standing in front of the model.
    pub fn looking_from(self, side: Side) -> Self {
        let (yaw, pitch) = match side {
            Side::Front => (0.0, 0.0),
            Side::Back => (180.0, 0.0),
            Side::Left => (-90.0, 0.0),
            Side::Right => (90.0, 0.0),
            Side::Top => (0.0, 90.0),
            Side::Bottom => (0.0, -90.0),
            Side::Corner => (32.0, 18.0),
        };
        Self { yaw, pitch, ..self }
    }

    /// Shows the whole model again, without turning.
    pub fn fitted(self) -> Self {
        Self { distance: 1.0, offset: [0.0; 3], flat: [0.0; 2], ..self }
    }

    /// Shows the whole model with room around it, for example for raised arms.
    pub fn fitted_for_poses(self) -> Self {
        Self { distance: ROOM, ..self.fitted() }
    }

    /// Positive steps move closer.
    pub fn zoomed(self, steps: f32) -> Self {
        self.with_distance(self.distance * ZOOM.powf(steps))
    }

    /// Turns by a distance in logical pixels, as if the user dragged.
    pub fn turned(self, by: Vector) -> Self {
        if !(by.x.is_finite() && by.y.is_finite()) {
            return self;
        }
        // The model follows the hand, so the camera goes the other way. Stopping at the poles
        // keeps the view from ever flipping over.
        let yaw = (self.yaw - by.x * TURN + 180.0).rem_euclid(360.0) - 180.0;
        let pitch = (self.pitch + by.y * TURN).clamp(-90.0, 90.0);
        Self { yaw, pitch, ..self }
    }

    /// The line of sight through a point of a viewer of `size` that shows `model`, in logical
    /// pixels from its top left corner. `level` is that of the [`View`](crate::View).
    pub fn ray(self, model: &Model, level: usize, at: Point, size: Size) -> Ray {
        let ray = self.eye(model.0.stand(level).subject, size).ray(at, size);
        Ray { origin: ray.0.array(), direction: ray.1.array() }
    }

    /// Where a point of `model` appears in a viewer of `size`. `None` behind the viewer.
    pub fn on_screen(
        self,
        model: &Model,
        level: usize,
        point: [f32; 3],
        size: Size,
    ) -> Option<Point> {
        self.eye(model.0.stand(level).subject, size).screen(point.into(), size)
    }

    /// Moves sideways by a distance in logical pixels, in a viewer of `size`: the point under
    /// the cursor stays under it.
    pub(crate) fn moved(self, by: Vector, size: Size) -> Self {
        if !(by.x.is_finite() && by.y.is_finite()) || size.height < 1.0 {
            return self;
        }
        let (right, up, _) = self.axes();
        let per_pixel = 2.0 * self.distance * half_height(size) / size.height;
        self.with_offset(self.offset() - right * (by.x * per_pixel) + up * (by.y * per_pixel))
    }

    /// Like [`Camera::zoomed`], but towards the cursor at `at` in a viewer of `size`.
    pub(crate) fn zoomed_at(self, steps: f32, at: Point, size: Size) -> Self {
        let closer = self.zoomed(steps);
        if size.width < 1.0 || size.height < 1.0 {
            return closer;
        }
        let (right, up, _) = self.axes();
        let (x, y) = centred(at, size);
        let reach = half_height(size) * (self.distance - closer.distance);
        let aspect = size.width / size.height;
        closer.with_offset(self.offset() + (right * (x * aspect) + up * y) * reach)
    }

    /// Moves the flat view by a distance in logical pixels.
    pub(crate) fn flat_moved(self, by: Vector, size: Size) -> Self {
        if !(by.x.is_finite() && by.y.is_finite()) {
            return self;
        }
        let pixels = flat_pixels(self.distance, size);
        self.with_flat([self.flat[0] - by.x / pixels, self.flat[1] - by.y / pixels])
    }

    /// Zooms the flat view towards the cursor.
    pub(crate) fn flat_zoomed_at(self, steps: f32, at: Point, size: Size) -> Self {
        let closer = self.zoomed(steps);
        let change =
            1.0 / flat_pixels(self.distance, size) - 1.0 / flat_pixels(closer.distance, size);
        let from_middle = [at.x - size.width / 2.0, at.y - size.height / 2.0];
        closer.with_flat([
            self.flat[0] + from_middle[0] * change,
            self.flat[1] + from_middle[1] * change,
        ])
    }

    /// Places the camera around a model in a viewer of `size`.
    pub(crate) fn eye(self, subject: Subject, size: Size) -> Eye {
        let (right, up, forward) = self.axes();
        let aspect = aspect(size);
        let target = subject.centre + self.offset() * subject.radius;
        let distance = self.distance * fit(aspect) * subject.radius;
        let position = target - forward * distance;
        // The model always lies between the two planes. Both leave room for the ground, which
        // would else end in a straight line in front of the model.
        let middle = (subject.centre - position).length();
        let near = ((middle - subject.radius * 1.05) * 0.3).max(subject.radius * 0.01);
        let far = middle + subject.radius * 40.0;
        let lens = Mat4::perspective(FIELD_OF_VIEW, aspect, near, far);
        let matrix = lens * Mat4::view(position, right, up, forward);
        Eye { position, right, up, forward, aspect, matrix }
    }

    /// Scale and offset that turn texture coordinates into positions between -1 and 1 in a
    /// viewer of `size`: `uv * scale + offset`, with the texture upright.
    pub(crate) fn flat_transform(self, size: Size) -> ([f32; 2], [f32; 2]) {
        let pixels = flat_pixels(self.distance, size);
        let scale = [2.0 * pixels / size.width.max(1.0), -2.0 * pixels / size.height.max(1.0)];
        let middle = [0.5 + self.flat[0], 0.5 + self.flat[1]];
        (scale, [-middle[0] * scale[0], -middle[1] * scale[1]])
    }

    /// Right, up and forward of the viewer. Built from the angles, so there is no direction in
    /// which they break down, not even straight from above.
    pub(crate) fn axes(self) -> (Vec3, Vec3, Vec3) {
        let (yaw, pitch) = (self.yaw.to_radians(), self.pitch.to_radians());
        let towards_eye = vec3(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos());
        let right = vec3(yaw.cos(), 0.0, -yaw.sin());
        (right, towards_eye.cross(right), -towards_eye)
    }

    fn offset(self) -> Vec3 {
        self.offset.into()
    }

    fn with_distance(self, distance: f32) -> Self {
        // An endless turn of the wheel ends at the limit; only no number at all is ignored.
        if distance.is_nan() {
            return self;
        }
        Self { distance: distance.clamp(DISTANCE.0, DISTANCE.1), ..self }
    }

    fn with_offset(self, offset: Vec3) -> Self {
        if !offset.is_finite() {
            return self;
        }
        let length = offset.length();
        let offset = if length > REACH { offset * (REACH / length) } else { offset };
        Self { offset: offset.array(), ..self }
    }

    fn with_flat(self, flat: [f32; 2]) -> Self {
        if !(flat[0].is_finite() && flat[1].is_finite()) {
            return self;
        }
        // The middle of the view stays on the texture.
        Self { flat: flat.map(|value| value.clamp(-0.5, 0.5)), ..self }
    }
}

fn aspect(size: Size) -> f32 {
    (size.width.max(1.0) / size.height.max(1.0)).clamp(0.01, 100.0)
}

/// Half the height of what the viewer shows at the point the camera turns around, in model
/// radii, at distance 1.
fn half_height(size: Size) -> f32 {
    fit(aspect(size)) * (FIELD_OF_VIEW / 2.0).tan()
}

/// How many radii away a ball has to be to fit into the viewer in both directions.
fn fit(aspect: f32) -> f32 {
    let upright = FIELD_OF_VIEW / 2.0;
    let level = (upright.tan() * aspect).atan();
    MARGIN / upright.min(level).sin()
}

/// Logical pixels per texture size in the flat view.
fn flat_pixels(distance: f32, size: Size) -> f32 {
    size.width.min(size.height).max(1.0) * FLAT_FILL / distance
}

/// A point of the viewer from -1 to 1 in both directions, with up being positive.
fn centred(at: Point, size: Size) -> (f32, f32) {
    (at.x / size.width * 2.0 - 1.0, 1.0 - at.y / size.height * 2.0)
}

/// A camera placed in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eye {
    pub position: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    aspect: f32,
    /// From the world to positions between -1 and 1, with depth from 0 to 1.
    pub matrix: Mat4,
}

impl Eye {
    /// The line of sight through a point of a viewer of `size`, in logical pixels from its top
    /// left corner.
    /// Returns where it starts and its direction, of length one.
    pub fn ray(&self, at: Point, size: Size) -> (Vec3, Vec3) {
        let (x, y) = centred(at, size);
        let reach = (FIELD_OF_VIEW / 2.0).tan();
        let direction =
            self.forward + self.right * (x * reach * self.aspect) + self.up * (y * reach);
        (self.position, direction.direction().unwrap_or(self.forward))
    }

    /// Where a point of the world appears in a viewer of `size`. `None` behind the viewer.
    pub fn screen(&self, point: Vec3, size: Size) -> Option<Point> {
        let place = self.matrix.project(point)?;
        Some(Point::new((place.x + 1.0) / 2.0 * size.width, (1.0 - place.y) / 2.0 * size.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size::new(800.0, 500.0);
    const SUBJECT: Subject = Subject { centre: vec3(0.5, 1.0, -2.0), radius: 0.7 };

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-3
    }

    fn on_screen(eye: &Eye, point: Vec3, size: Size) -> bool {
        eye.screen(point, size).is_some_and(|at| {
            (0.0..=size.width).contains(&at.x) && (0.0..=size.height).contains(&at.y)
        })
    }

    /// The point under the cursor, as far away as the middle of the model.
    fn at_depth_of_subject(eye: &Eye, cursor: Point) -> Vec3 {
        let (origin, direction) = eye.ray(cursor, SIZE);
        let depth = (SUBJECT.centre - eye.position).dot(eye.forward) / direction.dot(eye.forward);
        origin + direction * depth
    }

    #[test]
    fn sides_look_from_where_their_names_say() {
        let from = |side: Side| {
            let eye = Camera::default().looking_from(side).eye(SUBJECT, SIZE);
            (eye.position - SUBJECT.centre).direction().unwrap()
        };
        assert!(close(from(Side::Front), vec3(0.0, 0.0, 1.0)));
        assert!(close(from(Side::Back), vec3(0.0, 0.0, -1.0)));
        assert!(close(from(Side::Right), vec3(1.0, 0.0, 0.0)));
        assert!(close(from(Side::Left), vec3(-1.0, 0.0, 0.0)));
        assert!(close(from(Side::Top), vec3(0.0, 1.0, 0.0)));
        assert!(close(from(Side::Bottom), vec3(0.0, -1.0, 0.0)));
        let corner = from(Side::Corner);
        assert!(corner.x > 0.2 && corner.y > 0.2 && corner.z > 0.5, "{corner:?}");
        assert_eq!(Camera::default(), Camera::default().looking_from(Side::Corner));
    }

    #[test]
    fn the_front_view_has_right_on_the_right_and_up_at_the_top() {
        let eye = Camera::default().looking_from(Side::Front).eye(SUBJECT, SIZE);
        let middle = eye.screen(SUBJECT.centre, SIZE).unwrap();
        assert!((middle.x - 400.0).abs() < 0.01 && (middle.y - 250.0).abs() < 0.01);
        let right = eye.screen(SUBJECT.centre + vec3(0.1, 0.0, 0.0), SIZE).unwrap();
        let above = eye.screen(SUBJECT.centre + vec3(0.0, 0.1, 0.0), SIZE).unwrap();
        assert!(right.x > middle.x + 1.0 && (right.y - middle.y).abs() < 0.01);
        assert!(above.y < middle.y - 1.0 && (above.x - middle.x).abs() < 0.01);
    }

    #[test]
    fn the_ground_fills_most_of_the_viewer() {
        assert_eq!(Camera::at_body(Body::Ball), Camera::default());
        let camera = Camera::at_body(Body::Ground);
        assert!((35.0..=40.0).contains(&camera.pitch));
        // A square on the ground whose corners touch the ball around it.
        let ground = Subject { centre: vec3(0.0, 0.0, 0.0), radius: 8_f32.sqrt() };
        for size in [Size::new(900.0, 700.0), Size::new(560.0, 520.0)] {
            let eye = camera.eye(ground, size);
            let steps = || (0..40).map(|step| (step as f32 + 0.5) / 40.0);
            let is_ground = |x: f32, y: f32| {
                let at = Point::new(x * size.width, y * size.height);
                let (origin, direction) = eye.ray(at, size);
                let hit = origin + direction * (-origin.y / direction.y);
                direction.y < 0.0 && hit.x.abs() <= 2.0 && hit.z.abs() <= 2.0
            };
            let hits = steps().flat_map(|x| steps().map(move |y| (x, y)));
            let covered = hits.filter(|(x, y)| is_ground(*x, *y)).count() as f32 / 1600.0;
            assert!(covered > 0.6, "{size:?} {covered}");
        }
    }

    #[test]
    fn a_fitted_model_is_whole_in_wide_and_tall_viewers() {
        for size in [SIZE, Size::new(300.0, 900.0), Size::new(512.0, 512.0)] {
            for side in [Side::Front, Side::Top, Side::Corner, Side::Left] {
                let eye = Camera::default().looking_from(side).eye(SUBJECT, size);
                for axis in [eye.right, eye.up] {
                    for sign in [-1.0, 1.0] {
                        let edge = SUBJECT.centre + axis * (SUBJECT.radius * sign);
                        assert!(on_screen(&eye, edge, size), "{size:?} {side:?}");
                    }
                }
                // And it is not lost in the distance: the ball covers most of the short side.
                let edge = eye.screen(SUBJECT.centre + eye.up * SUBJECT.radius, size).unwrap();
                let covered = (size.height / 2.0 - edge.y) * 2.0 / size.width.min(size.height);
                assert!(covered > 0.85, "{size:?} {side:?} {covered}");
            }
        }
    }

    #[test]
    fn rays_and_screen_points_agree() {
        let camera = Camera::default().turned(Vector::new(130.0, -45.0)).zoomed(2.0);
        let eye = camera.moved(Vector::new(40.0, 25.0), SIZE).eye(SUBJECT, SIZE);
        for at in [Point::new(0.0, 0.0), Point::new(123.0, 456.0), Point::new(799.0, 250.0)] {
            let (origin, direction) = eye.ray(at, SIZE);
            assert!((direction.length() - 1.0).abs() < 1e-5);
            for distance in [0.5, 3.0, 9.0] {
                let back = eye.screen(origin + direction * distance, SIZE).unwrap();
                assert!((back.x - at.x).abs() < 0.05 && (back.y - at.y).abs() < 0.05, "{back:?}");
            }
        }
        let behind = eye.position - eye.forward;
        assert!(eye.screen(behind, SIZE).is_none());
    }

    #[test]
    fn turning_follows_the_hand_and_never_flips() {
        let start = Camera::default().looking_from(Side::Front);
        let eye = start.turned(Vector::new(50.0, 0.0)).eye(SUBJECT, SIZE);
        // Dragging to the right brings the left side into view.
        assert!(eye.position.x < SUBJECT.centre.x);
        let eye = start.turned(Vector::new(0.0, 50.0)).eye(SUBJECT, SIZE);
        assert!(eye.position.y > SUBJECT.centre.y);

        let mut camera = start;
        for _ in 0..100 {
            camera = camera.turned(Vector::new(7.0, 31.0));
            let eye = camera.eye(SUBJECT, SIZE);
            assert!(eye.up.y >= -1e-6, "upside down: {camera:?}");
            assert!(on_screen(&eye, SUBJECT.centre, SIZE));
        }
        // Straight from above is reached and stays usable.
        assert_eq!(camera.pitch, 90.0);
        let eye = camera.eye(SUBJECT, SIZE);
        assert!(close(eye.forward, vec3(0.0, -1.0, 0.0)));
        assert!((eye.right.length() - 1.0).abs() < 1e-5 && (eye.up.length() - 1.0).abs() < 1e-5);
        // A full turn comes back to the start.
        let around = start.turned(Vector::new(360.0 / TURN, 0.0));
        assert!((around.yaw - start.yaw).abs() < 1e-3);
        assert_eq!(start.turned(Vector::new(f32::NAN, 1.0)), start);
    }

    #[test]
    fn moving_keeps_the_point_under_the_cursor() {
        let camera = Camera::default().zoomed(3.0);
        let eye = camera.eye(SUBJECT, SIZE);
        let grabbed = Point::new(300.0, 200.0);
        // The point of the model under the cursor, at the depth the camera turns around.
        let point = at_depth_of_subject(&eye, grabbed);
        let by = Vector::new(75.0, -40.0);
        let after = camera.moved(by, SIZE).eye(SUBJECT, SIZE).screen(point, SIZE).unwrap();
        assert!((after.x - grabbed.x - by.x).abs() < 0.1, "{after:?}");
        assert!((after.y - grabbed.y - by.y).abs() < 0.1, "{after:?}");
    }

    #[test]
    fn zooming_goes_towards_the_cursor() {
        let camera = Camera::default().looking_from(Side::Front);
        let eye = camera.eye(SUBJECT, SIZE);
        let cursor = Point::new(520.0, 180.0);
        let point = at_depth_of_subject(&eye, cursor);
        let closer = camera.zoomed_at(2.0, cursor, SIZE);
        assert!(closer.distance < camera.distance);
        let after = closer.eye(SUBJECT, SIZE).screen(point, SIZE).unwrap();
        assert!((after.x - cursor.x).abs() < 0.1 && (after.y - cursor.y).abs() < 0.1, "{after:?}");
        // In the middle it is the same as the plain zoom.
        let middle = Point::new(400.0, 250.0);
        assert_eq!(camera.zoomed_at(2.0, middle, SIZE).distance, camera.zoomed(2.0).distance);
        assert_eq!(camera.zoomed_at(2.0, middle, SIZE).offset, [0.0; 3]);
    }

    #[test]
    fn the_model_cannot_be_lost() {
        let mut camera = Camera::default();
        for _ in 0..200 {
            camera = camera.zoomed(-3.0).moved(Vector::new(900.0, 700.0), SIZE);
        }
        assert!(camera.distance <= DISTANCE.1);
        let eye = camera.eye(SUBJECT, SIZE);
        // Some part of the ball around the model is still in the picture.
        let nearest = SUBJECT.centre + camera.offset().direction().unwrap() * SUBJECT.radius;
        assert!(on_screen(&eye, nearest, SIZE), "{camera:?}");

        for _ in 0..200 {
            camera = camera.zoomed_at(5.0, Point::new(10.0, 10.0), SIZE);
        }
        assert!(camera.distance >= DISTANCE.0);
        assert!(camera.offset().length() <= REACH + 1e-4);
        let far = camera.zoomed(f32::INFINITY);
        assert!(far.distance.is_finite() && far.distance > 0.0);
        assert_eq!(camera.zoomed(f32::NAN), camera);

        let fitted = camera.fitted();
        assert_eq!((fitted.distance, fitted.offset, fitted.flat), (1.0, [0.0; 3], [0.0; 2]));
        assert_eq!((fitted.yaw, fitted.pitch), (camera.yaw, camera.pitch));
    }

    #[test]
    fn the_model_lies_between_the_near_and_far_planes() {
        for steps in [-12.0, 0.0, 6.0, 30.0] {
            let camera = Camera::default().zoomed(steps);
            let eye = camera.eye(SUBJECT, SIZE);
            let behind = SUBJECT.centre + eye.forward * SUBJECT.radius;
            let depth = eye.matrix.project(behind).unwrap().z;
            assert!((0.0..1.0).contains(&depth), "{steps} {depth}");
        }
    }

    #[test]
    fn the_flat_view_shows_the_whole_texture_upright() {
        let (scale, offset) = Camera::default().flat_transform(SIZE);
        let place = |u: f32, v: f32| [u * scale[0] + offset[0], v * scale[1] + offset[1]];
        // The first texel is at the top left.
        let (first, last) = (place(0.0, 0.0), place(1.0, 1.0));
        assert!(first[0] < 0.0 && first[1] > 0.0 && last[0] > 0.0 && last[1] < 0.0);
        assert!(first[1] <= 1.0 && first[1] > 0.8 && last[1] >= -1.0, "{first:?} {last:?}");
        // Square texels: the same number of pixels in both directions.
        let wide = (last[0] - first[0]) * SIZE.width;
        let high = (first[1] - last[1]) * SIZE.height;
        assert!((wide - high).abs() < 0.01);
    }

    #[test]
    fn the_flat_view_moves_and_zooms_under_the_cursor() {
        let pixel = |camera: Camera, u: f32, v: f32| {
            let (scale, offset) = camera.flat_transform(SIZE);
            let (x, y) = (u * scale[0] + offset[0], v * scale[1] + offset[1]);
            Point::new((x + 1.0) / 2.0 * SIZE.width, (1.0 - y) / 2.0 * SIZE.height)
        };
        let camera = Camera::default();
        let before = pixel(camera, 0.3, 0.6);
        let moved = pixel(camera.flat_moved(Vector::new(30.0, -20.0), SIZE), 0.3, 0.6);
        assert!(
            (moved.x - before.x - 30.0).abs() < 0.01 && (moved.y - before.y + 20.0).abs() < 0.01
        );

        let zoomed = camera.flat_zoomed_at(4.0, before, SIZE);
        let after = pixel(zoomed, 0.3, 0.6);
        assert!((after.x - before.x).abs() < 0.01 && (after.y - before.y).abs() < 0.01);
        let (near, far) = (pixel(zoomed, 0.0, 0.0), pixel(zoomed, 1.0, 1.0));
        assert!(far.x - near.x > 1.5 * (pixel(camera, 1.0, 1.0).x - pixel(camera, 0.0, 0.0).x));

        let mut lost = camera;
        for _ in 0..50 {
            lost = lost.flat_moved(Vector::new(-500.0, 900.0), SIZE);
        }
        assert!(lost.flat[0] <= 0.5 && lost.flat[1] >= -0.5);
    }
}
