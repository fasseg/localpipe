//! Straightens models that were made in the pose of the camera.
//!
//! An object that was photographed from above comes out leaning, and turned like in the picture.
//! The camera itself is level, so the lean is a pure pitch around the left-right axis (X). It is
//! found where the model stands on its widest base. Thin things such as a bicycle have no base;
//! there the plane that they lie in has to be upright. If neither is clear, the model stays as it is.

use std::ops::RangeInclusive;
use std::path::Path;

use serde_json::{Value, json};

use crate::files;

/// Degrees around +X that are tried. Cameras look down at objects, which takes a negative pitch.
const PITCHES: RangeInclusive<i32> = -60..=10;
/// How far above the lowest point the base may reach, as shares of the model's size. The narrow
/// ones find the exact angle, the widest one decides whether an uneven base counts.
const TOLERANCES: [f64; 3] = [0.005, 0.01, 0.02];
/// From this share of the footprint on, a base is certain.
const SURE_BASE: f64 = 0.5;
/// Enough for things that are wider than their base, but only if the camera looked down: the soles
/// of characters are as large, and their toes often point down a little.
const SMALL_BASE: f64 = 0.15;
/// The steepest pitch that a small base can prove. Further away, any flat side may look like one.
const SMALL_BASE_PITCH: f64 = -25.0;
/// A real base is gone when the model leans this many degrees further. A lying log is not.
const PEAK_WIDTH: u32 = 10;
/// Turning has to make the bounding rectangle smaller than this share, or the model is round.
const SQUARER: f64 = 0.97;
/// Thickness of a thin thing compared with its narrower side, both as standard deviations. A bicycle
/// has 0.13, people with stretched arms about 0.25.
const THIN: f64 = 0.17;
/// The pitch of thin things. A steeper one may as well be a plate on a table.
const THIN_PITCHES: RangeInclusive<f64> = -45.0..=-3.0;
/// Changes below this many degrees are not worth it.
const LEAST_CHANGE: f64 = 0.5;

const JSON_START: usize = 20;
const FLOAT: u64 = 5126;

type Point = [f64; 3];
type Flat = [f64; 2];

/// Degrees around +X, then around +Y, both right-handed.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pose {
    pitch: f64,
    turn: f64,
}

/// Straightens the GLB if it is clear how. Whatever goes wrong, the file stays usable.
pub fn straighten(path: &Path) {
    let result = std::fs::read(path).map_err(|e| e.to_string()).and_then(|glb| {
        let Some(glb) = straightened(&glb)? else { return Ok(()) };
        files::write(path, &glb).map_err(|e| e.to_string())
    });
    if let Err(problem) = result {
        tracing::warn!("{} is not straightened: {problem}", path.display());
    }
}

/// The new file, or None if the model should stay as it is.
fn straightened(glb: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let (mut document, rest) = split(glb).ok_or("it is not a complete GLB")?;
    let node = only_node(&document).ok_or("it is not one plain mesh")?;
    let points = points(&document, node, rest).ok_or("its vertices cannot be read")?;
    let Some(pose) = upright_pose(&points) else { return Ok(None) };
    if pose.pitch.abs() < LEAST_CHANGE && pose.turn.abs() < LEAST_CHANGE {
        return Ok(None);
    }
    tracing::info!("straightened by {:.1}, turned by {:.1} degrees", pose.pitch, pose.turn);
    document["nodes"][node]["rotation"] = json!(pose.quaternion());
    let mut text = document.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let length = |bytes: usize| u32::try_from(bytes).map_err(|e| e.to_string());
    let mut result = glb[..8].to_vec();
    result.extend(length(JSON_START + text.len() + rest.len())?.to_le_bytes());
    result.extend(length(text.len())?.to_le_bytes());
    result.extend(b"JSON");
    result.extend(text);
    result.extend(rest);
    Ok(Some(result))
}

/// The JSON of a GLB and all bytes after it.
fn split(glb: &[u8]) -> Option<(Value, &[u8])> {
    let is_glb = glb.starts_with(b"glTF\x02\0\0\0") && glb.get(16..JSON_START)? == b"JSON";
    if !is_glb || number(glb, 8)? != glb.len() {
        return None;
    }
    let end = JSON_START.checked_add(number(glb, 12)?)?;
    let document = serde_json::from_slice(glb.get(JSON_START..end)?).ok()?;
    Some((document, &glb[end..]))
}

fn number(bytes: &[u8], at: usize) -> Option<usize> {
    let bytes = bytes.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_le_bytes(bytes.try_into().ok()?)).ok()
}

fn index(value: &Value) -> Option<usize> {
    usize::try_from(value.as_u64()?).ok()
}

/// The engine writes a single node without a transform. Anything else would need more care.
fn only_node(document: &Value) -> Option<usize> {
    let [scene] = document["scenes"].as_array()?.as_slice() else { return None };
    let [node] = scene["nodes"].as_array()?.as_slice() else { return None };
    let node = index(node)?;
    let content = document["nodes"].get(node)?.as_object()?;
    let transforms = ["matrix", "rotation", "translation", "scale", "children", "skin"];
    let is_plain = !transforms.iter().any(|key| content.contains_key(*key));
    (is_plain && document.get("animations").is_none()).then_some(node)
}

/// All vertices of the node's mesh. `rest` starts with the header of the binary part.
fn points(document: &Value, node: usize, rest: &[u8]) -> Option<Vec<Point>> {
    if rest.get(4..8)? != b"BIN\0" {
        return None;
    }
    let data = rest.get(8..number(rest, 0)?.checked_add(8)?)?;
    let mesh = document["meshes"].get(index(&document["nodes"][node]["mesh"])?)?;
    let mut points = vec![];
    for part in mesh["primitives"].as_array()? {
        let accessor = document["accessors"].get(index(&part["attributes"]["POSITION"])?)?;
        let is_plain = accessor["componentType"].as_u64() == Some(FLOAT)
            && accessor["type"] == "VEC3"
            && accessor.get("sparse").is_none();
        if !is_plain {
            return None;
        }
        let view = document["bufferViews"].get(index(&accessor["bufferView"])?)?;
        let or = |value: &Value, usual| if value.is_null() { Some(usual) } else { index(value) };
        let start = or(&view["byteOffset"], 0)?.checked_add(or(&accessor["byteOffset"], 0)?)?;
        let step = or(&view["byteStride"], 12)?;
        for vertex in 0..index(&accessor["count"])? {
            let at = start.checked_add(vertex.checked_mul(step)?)?;
            let bytes = data.get(at..at.checked_add(12)?)?;
            let value = |axis: usize| {
                let bytes = [0, 1, 2, 3].map(|byte| bytes[axis * 4 + byte]);
                f64::from(f32::from_le_bytes(bytes))
            };
            points.push([value(0), value(1), value(2)]);
        }
    }
    let is_usable = !points.is_empty() && points.iter().flatten().all(|value| value.is_finite());
    is_usable.then_some(points)
}

fn upright_pose(points: &[Point]) -> Option<Pose> {
    pose_on_base(points).or_else(|| pose_of_thin(points))
}

/// Lets the model stand on its widest base and look straight ahead.
fn pose_on_base(points: &[Point]) -> Option<Pose> {
    let size = (0..3).map(|axis| extent(points.iter().map(|p| p[axis]))).fold(0.0, f64::max);
    let coarse: Vec<(i32, f64)> =
        PITCHES.map(|pitch| (pitch, Base::at(points, size, f64::from(pitch)).fit)).collect();
    let (rough, fit) = coarse.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let is_peak = coarse
        .iter()
        .all(|(pitch, other)| pitch.abs_diff(rough) < PEAK_WIDTH || *other < fit / 2.0);
    if !is_peak {
        return None;
    }
    let (pitch, base) = (-10..=10)
        .map(|step| f64::from(rough) + f64::from(step) / 10.0)
        .map(|pitch| (pitch, Base::at(points, size, pitch)))
        .max_by(|a, b| a.1.fit.total_cmp(&b.1.fit))?;
    if base.share >= SURE_BASE {
        return Some(Pose { pitch, turn: squaring_turn(&base.footprint) });
    }
    // The outline of such a model says little about where its front is.
    (base.share >= SMALL_BASE && (SMALL_BASE_PITCH..0.0).contains(&pitch))
        .then_some(Pose { pitch, turn: 0.0 })
}

/// What a model stands on at one pitch.
struct Base {
    /// Outline of the whole model, seen from above.
    footprint: Vec<Flat>,
    /// Share of the footprint that the base covers, with the widest tolerance.
    share: f64,
    /// The mean share of all tolerances.
    fit: f64,
}

impl Base {
    fn at(points: &[Point], size: f64, pitch: f64) -> Self {
        let (sine, cosine) = pitch.to_radians().sin_cos();
        let height = |p: &Point| cosine * p[1] - sine * p[2];
        let flat = |p: &Point| [p[0], sine * p[1] + cosine * p[2]];
        let lowest = points.iter().map(height).fold(f64::INFINITY, f64::min);
        let footprint = hull(points.iter().map(flat).collect());
        let whole = area(&footprint).max(f64::MIN_POSITIVE);
        let shares = TOLERANCES.map(|tolerance| {
            let top = lowest + tolerance * size;
            area(&hull(points.iter().filter(|p| height(p) <= top).map(flat).collect())) / whole
        });
        let fit = shares.iter().sum::<f64>() / shares.len() as f64;
        Self { footprint, share: shares[shares.len() - 1], fit }
    }
}

/// The turn of at most 45 degrees after which the outline fits best into a rectangle along the
/// axes. The side that faced the camera most is in front then.
fn squaring_turn(outline: &[Flat]) -> f64 {
    let rectangle = |turn: f64| {
        let (sine, cosine) = turn.to_radians().sin_cos();
        extent(outline.iter().map(|[x, z]| cosine * x + sine * z))
            * extent(outline.iter().map(|[x, z]| cosine * z - sine * x))
    };
    // The smallest rectangle always lies along one of the edges.
    let edges = outline.iter().zip(outline.iter().cycle().skip(1));
    let turns = edges.map(|(a, b)| {
        let angle = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
        (angle + 45.0).rem_euclid(90.0) - 45.0
    });
    let best = turns.min_by(|a, b| rectangle(*a).total_cmp(&rectangle(*b))).unwrap_or(0.0);
    if rectangle(best) < rectangle(0.0) * SQUARER { best } else { 0.0 }
}

/// Makes the plane of a thin model upright and lets it look straight ahead.
fn pose_of_thin(points: &[Point]) -> Option<Pose> {
    let mut plane = Plane::fit(points);
    // Handlebars and pedals stick out. What is close to the plane tells more about it.
    for _ in 0..10 {
        let limit = 2.0 * plane.thickness;
        let near: Vec<Point> =
            points.iter().filter(|p| plane.distance(p) <= limit).copied().collect();
        plane = Plane::fit(&near);
    }
    let [x, y, z] = plane.normal;
    let pitch = y.atan2(z).to_degrees();
    let turn = -x.atan2(y.hypot(z)).to_degrees();
    let is_clear = plane.thinness < THIN && THIN_PITCHES.contains(&pitch) && turn.abs() <= 45.0;
    is_clear.then_some(Pose { pitch, turn })
}

struct Plane {
    centre: Point,
    /// Points towards the camera.
    normal: Point,
    /// Standard deviation of the distances to the plane.
    thickness: f64,
    /// Thickness compared with the narrower side.
    thinness: f64,
}

impl Plane {
    fn fit(points: &[Point]) -> Self {
        let count = points.len() as f64;
        let centre = [0, 1, 2].map(|axis| points.iter().map(|p| p[axis]).sum::<f64>() / count);
        let spread = [0, 1, 2].map(|a| {
            [0, 1, 2].map(|b| {
                points.iter().map(|p| (p[a] - centre[a]) * (p[b] - centre[b])).sum::<f64>() / count
            })
        });
        let total = spread[0][0] + spread[1][1] + spread[2][2];
        let times = |v: &Point| spread.map(|row| dot(&row, v));
        // Repeated multiplication with `total - spread` leaves the direction of least spread.
        let mut normal = [0.1, 0.1, 1.0];
        for _ in 0..500 {
            let less = times(&normal);
            let next = [0, 1, 2].map(|axis| total * normal[axis] - less[axis]);
            let length = dot(&next, &next).sqrt().max(f64::MIN_POSITIVE);
            normal = next.map(|value| value / length);
        }
        if normal[2] < 0.0 {
            normal = normal.map(|value| -value);
        }
        let variance = dot(&normal, &times(&normal)).max(0.0);
        // The spreads along the other two directions, from their sum and their product.
        let minor = |a: usize, b: usize| spread[a][a] * spread[b][b] - spread[a][b] * spread[a][b];
        let sum = total - variance;
        let product = minor(0, 1) + minor(1, 2) + minor(0, 2) - variance * sum;
        let narrower = (sum - (sum * sum - 4.0 * product).max(0.0).sqrt()) / 2.0;
        let thinness = (variance / narrower.max(f64::MIN_POSITIVE)).sqrt();
        Self { centre, normal, thickness: variance.sqrt(), thinness }
    }

    fn distance(&self, point: &Point) -> f64 {
        dot(&[0, 1, 2].map(|axis| point[axis] - self.centre[axis]), &self.normal).abs()
    }
}

impl Pose {
    /// As glTF wants it: x, y, z, w.
    fn quaternion(self) -> [f64; 4] {
        let (sx, cx) = (self.pitch.to_radians() / 2.0).sin_cos();
        let (sy, cy) = (self.turn.to_radians() / 2.0).sin_cos();
        [cy * sx, sy * cx, -sy * sx, cy * cx]
    }
}

fn dot(a: &Point, b: &Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn extent(values: impl Iterator<Item = f64>) -> f64 {
    let (low, high) =
        values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| (low.min(v), high.max(v)));
    high - low
}

/// Corners of the convex hull, counter-clockwise.
fn hull(mut points: Vec<Flat>) -> Vec<Flat> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let half = |points: &mut dyn Iterator<Item = &Flat>| {
        let mut side: Vec<Flat> = vec![];
        for point in points {
            while let [.., a, b] = side.as_slice()
                && (b[0] - a[0]) * (point[1] - a[1]) <= (b[1] - a[1]) * (point[0] - a[0])
            {
                side.pop();
            }
            side.push(*point);
        }
        side.pop(); // the other half starts with it
        side
    };
    let mut corners = half(&mut points.iter());
    corners.extend(half(&mut points.iter().rev()));
    corners
}

fn area(corners: &[Flat]) -> f64 {
    let next = corners.iter().cycle().skip(1);
    corners.iter().zip(next).map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum::<f64>() / 2.0
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Points all over a block between two corners.
    fn block(low: Point, high: Point) -> Vec<Point> {
        let mut points = vec![];
        for number in 0..11 * 11 * 11 {
            let steps = [number % 11, number / 11 % 11, number / 121];
            points.push(
                [0, 1, 2].map(|axis| {
                    low[axis] + (high[axis] - low[axis]) * f64::from(steps[axis]) / 10.0
                }),
            );
        }
        points
    }

    fn table() -> Vec<Point> {
        let mut points = block([-0.5, 0.6, -0.3], [0.5, 0.7, 0.3]);
        for (x, z) in [(-0.5, -0.3), (0.42, -0.3), (-0.5, 0.22), (0.42, 0.22)] {
            points.extend(block([x, 0.0, z], [x + 0.08, 0.6, z + 0.08]));
        }
        points
    }

    /// Two wheels, a frame and a handlebar, 0.02 thin except for the bar.
    fn bicycle() -> Vec<Point> {
        let mut points = block([-0.3, 0.3, -0.01], [0.3, 0.5, 0.01]);
        for number in 0..720 {
            let (sine, cosine) = f64::from(number).to_radians().sin_cos();
            let side = if number < 360 { -0.3 } else { 0.3 };
            let z = if number % 2 == 0 { -0.01 } else { 0.01 };
            points.push([side + 0.2 * cosine, 0.2 + 0.2 * sine, z]);
        }
        points.extend((-15..=15).map(|z| [-0.3, 0.55, f64::from(z) / 100.0]));
        points
    }

    /// Stretched arms and small soles, with the toes in front.
    fn person() -> Vec<Point> {
        let mut points = block([-0.12, 0.45, -0.1], [0.12, 1.0, 0.1]);
        points.extend(block([-0.5, 0.75, -0.04], [0.5, 0.82, 0.04]));
        for x in [-0.12, 0.04] {
            points.extend(block([x, 0.0, -0.05], [x + 0.08, 0.45, 0.05]));
            points.extend(block([x, 0.0, -0.05], [x + 0.08, 0.04, 0.12]));
        }
        points
    }

    fn turned(points: &[Point], turn: f64) -> Vec<Point> {
        let (sine, cosine) = turn.to_radians().sin_cos();
        points.iter().map(|[x, y, z]| [cosine * x + sine * z, *y, cosine * z - sine * x]).collect()
    }

    fn pitched(points: &[Point], pitch: f64) -> Vec<Point> {
        let (sine, cosine) = pitch.to_radians().sin_cos();
        points.iter().map(|[x, y, z]| [*x, cosine * y - sine * z, sine * y + cosine * z]).collect()
    }

    /// The model as a camera sees it that looks down by `pitch` degrees.
    fn seen(points: &[Point], pitch: f64, turn: f64) -> Vec<Point> {
        pitched(&turned(points, turn), pitch)
    }

    fn assert_pose(points: &[Point], pitch: f64, turn: f64) {
        let pose = upright_pose(points).expect("a clear pose");
        let is_close = (pose.pitch - pitch).abs() < 0.6 && (pose.turn - turn).abs() < 0.6;
        assert!(is_close, "{pose:?} instead of {pitch}, {turn}");
    }

    #[test]
    fn things_with_a_wide_base_stand_on_it_and_look_ahead() {
        let crate_ = block([-0.5, 0.0, -0.3], [0.5, 0.5, 0.3]);
        for points in [crate_, table()] {
            for (pitch, turn) in [(19.3, 30.0), (7.5, -40.0), (45.0, 10.0), (-5.0, 0.0)] {
                assert_pose(&seen(&points, pitch, turn), -pitch, -turn);
            }
            // The side that faced the camera most comes to the front, not the one that was there.
            assert_pose(&seen(&points, 20.0, 60.0), -20.0, 30.0);
        }
    }

    #[test]
    fn round_things_are_only_straightened() {
        let barrel: Vec<Point> = (0..720)
            .map(|number| {
                let (sine, cosine) = f64::from(number).to_radians().sin_cos();
                [0.3 * cosine, if number < 360 { 0.0 } else { 0.8 }, 0.3 * sine]
            })
            .collect();
        assert_pose(&seen(&barrel, 15.0, 0.0), -15.0, 0.0);
    }

    #[test]
    fn thin_things_are_straightened_by_their_plane() {
        assert_pose(&seen(&bicycle(), 14.0, 10.0), -14.0, -10.0);
        // This could be anything, for example a picture on a table.
        assert_eq!(upright_pose(&seen(&bicycle(), 55.0, 0.0)), None);
    }

    #[test]
    fn unclear_models_stay_as_they_are() {
        // A person on small soles, photographed from high above.
        assert_eq!(upright_pose(&seen(&person(), 35.0, 0.0)), None);
        // The toes point down a little, as they often do.
        assert_eq!(upright_pose(&seen(&person(), -5.0, 3.0)), None);
        // A tall post with a round end, and a log that lies equally well at every pitch.
        let round = |along: usize| -> Vec<Point> {
            let mut points = vec![];
            for number in 0..36 * 19 {
                let (sine, cosine) = f64::from(number % 36 * 10).to_radians().sin_cos();
                let (out, up) = f64::from(number / 36 * 10).to_radians().sin_cos();
                let end = if up < 0.0 { 0.0 } else { 0.8 };
                let mut point = [0.0; 3];
                point[along] = end + 0.1 * up;
                point[(along + 1) % 3] = 0.1 * out * cosine;
                point[(along + 2) % 3] = 0.1 * out * sine;
                points.push(point);
            }
            points
        };
        assert_eq!(upright_pose(&seen(&round(1), 20.0, 0.0)), None);
        assert_eq!(upright_pose(&seen(&round(0), 20.0, 0.0)), None);
        assert_eq!(upright_pose(&[[0.0; 3]]), None);
    }

    /// A GLB as the engine writes it, with bytes after the vertices that must survive.
    fn glb(points: &[Point], change: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mut data: Vec<u8> =
            points.iter().flatten().flat_map(|value| (*value as f32).to_le_bytes()).collect();
        let vertices = data.len();
        data.extend(b"pictures");
        let mut document = json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "type": "VEC3", "count": points.len()}
            ],
            "bufferViews": [{"buffer": 0, "byteLength": vertices}],
            "buffers": [{"byteLength": data.len()}],
        });
        change(&mut document);
        let mut text = document.to_string().into_bytes();
        text.resize(text.len().next_multiple_of(4), b' ');
        let mut glb = b"glTF\x02\0\0\0".to_vec();
        glb.extend((28 + text.len() as u32 + data.len() as u32).to_le_bytes());
        glb.extend((text.len() as u32).to_le_bytes());
        glb.extend(b"JSON");
        glb.extend(text);
        glb.extend((data.len() as u32).to_le_bytes());
        glb.extend(b"BIN\0");
        glb.extend(data);
        glb
    }

    /// Applies a quaternion to a point.
    fn rotated([x, y, z, w]: [f64; 4], p: &Point) -> Point {
        let cross = |a: &Point, b: &Point| {
            [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
        };
        let axis = [x, y, z];
        let once = cross(&axis, p);
        let twice = cross(&axis, &once);
        [0, 1, 2].map(|i| p[i] + 2.0 * (w * once[i] + twice[i]))
    }

    #[test]
    fn only_the_rotation_in_the_file_changes() {
        let leaning = seen(&table(), 20.0, 30.0);
        let before = glb(&leaning, |_| ());
        let after = straightened(&before).unwrap().expect("a new file");
        let ((mut old, old_rest), (new, new_rest)) =
            (split(&before).unwrap(), split(&after).unwrap());
        assert_eq!(old_rest, new_rest);
        let rotation: [f64; 4] =
            serde_json::from_value(new["nodes"][0]["rotation"].clone()).unwrap();
        old["nodes"][0]["rotation"] = new["nodes"][0]["rotation"].clone();
        assert_eq!(old, new);
        for (point, wanted) in leaning.iter().zip(table()) {
            let point = rotated(rotation, point);
            assert!((0..3).all(|axis| (point[axis] - wanted[axis]).abs() < 0.02), "{point:?}");
        }
        assert_eq!(straightened(&glb(&table(), |_| ())), Ok(None), "it stands already");
    }

    #[test]
    fn broken_and_unexpected_files_pass_through() {
        let leaning = seen(&table(), 20.0, 30.0);
        let good = glb(&leaning, |_| ());
        let mut files: Vec<Vec<u8>> = vec![vec![], b"chest of drawers, not a model".to_vec()];
        files.extend([10, 19, 100, good.len() - 1].map(|length| good[..length].to_vec()));
        let mut long_json = good.clone();
        long_json[12..16].fill(0xff);
        files.push(long_json);
        let mut infinite = leaning.clone();
        infinite[5][1] = f64::INFINITY;
        files.push(glb(&infinite, |_| ()));
        files.push(glb(&[], |_| ()));
        let changes: [(&str, Value); 8] = [
            ("/accessors/0/count", json!(u64::MAX)),
            ("/accessors/0/count", json!(leaning.len() + 1)),
            ("/accessors/0/componentType", json!(5123)),
            ("/accessors/0/bufferView", json!(7)),
            ("/nodes/0", json!({"mesh": 0, "scale": [2, 1, 1]})),
            ("/nodes/0", json!({"mesh": 3})),
            ("/scenes/0/nodes", json!([0, 1])),
            ("/meshes", json!("none")),
        ];
        for (place, value) in changes {
            files.push(glb(&leaning, |document| *document.pointer_mut(place).unwrap() = value));
        }
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("model.glb");
        for (number, file) in files.iter().enumerate() {
            assert!(straightened(file).is_err(), "file {number}");
            std::fs::write(&path, file).unwrap();
            straighten(&path);
            assert_eq!(&std::fs::read(&path).unwrap(), file, "file {number}");
        }
        straighten(&folder.path().join("missing.glb"));
        std::fs::write(&path, &good).unwrap();
        straighten(&path);
        assert_ne!(std::fs::read(&path).unwrap(), good);
    }

    /// For `job.rs`: a file that gets straightened.
    pub fn leaning_glb() -> Vec<u8> {
        glb(&seen(&table(), 20.0, 30.0), |_| ())
    }
}
