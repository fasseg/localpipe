//! The movements that come with the app: how the bones turn at every moment of them. They belong to a
//! figure of their own, and `Skeleton::play` puts them onto a character.

use std::collections::HashMap;
use std::sync::LazyLock;

use gltf::Gltf;
use gltf::animation::Property;
use lp_core::Movement;
use lp_core::rig::Bone;

use crate::LoadError;
use crate::accessor::floats;
use crate::load::damaged;
use crate::math::{Mat4, Vec3};

const BONES: usize = Bone::ALL.len();
/// The bones that stand on the ground.
pub const FEET: [Bone; 4] = [Bone::LeftFoot, Bone::LeftToes, Bone::RightFoot, Bone::RightToes];

/// Values at the moments of a movement, which begin at 0 and rise.
#[derive(Debug)]
struct Track<const N: usize> {
    times: Vec<f32>,
    values: Vec<[f32; N]>,
}

#[derive(Debug, Default)]
struct Clip {
    /// How each bone is turned away from its parent. Those without a track stay with it.
    turns: [Option<Track<4>>; BONES],
    hips: Option<Track<3>>,
}

#[derive(Debug)]
struct Movements {
    /// Where each bone of the figure begins in rest, seen from its parent. In this file, the hips
    /// are one unit above the ground, and all bones are in line with the axes of the model.
    offsets: [Vec3; BONES],
    clips: HashMap<String, Clip>,
}

/// One moment of a movement.
#[derive(Debug, Clone, PartialEq)]
pub struct Moment {
    /// How each bone is turned away from how it is in rest, with the arms stretched out to the
    /// sides: a turn in the space of the model that includes those of its parents.
    pub turned: [Mat4; BONES],
    /// Where the hips are, as a multiple of their height above the ground in rest.
    pub hips: Vec3,
    /// How far the lowest foot is above where it is in rest, as a multiple of the same height.
    pub rise: f32,
}

static MOVEMENTS: LazyLock<Movements> = LazyLock::new(|| {
    let file = include_bytes!("../../../movements/movements.glb");
    Movements::read(file).expect("a test reads this file")
});

/// What the bones do after a movement has been playing for some seconds. `None` if the movement
/// is not in the file, which a test rules out.
pub fn at(movement: &Movement, playing: f32) -> Option<Moment> {
    MOVEMENTS.at(&movement.id, movement.moment(playing))
}

impl Movements {
    fn read(file: &[u8]) -> Result<Self, LoadError> {
        let Gltf { document, blob } =
            Gltf::from_slice_without_validation(file).map_err(|_| damaged())?;
        let blob = blob.unwrap_or_default();
        let named = |name: Option<&str>| Bone::ALL.into_iter().find(|b| Some(b.name()) == name);
        let mut offsets = [Vec3::ZERO; BONES];
        for node in document.nodes() {
            if let Some(bone) = named(node.name()) {
                offsets[bone as usize] = node.transform().decomposed().0.into();
            }
        }
        let mut clips = HashMap::new();
        for animation in document.animations() {
            let mut clip = Clip::default();
            for channel in animation.channels() {
                let target = channel.target();
                let bone = named(target.node().name()).ok_or_else(damaged)?;
                let sampler = channel.sampler();
                let times = floats::<1>(&sampler.input(), &blob)?;
                let times = times.into_iter().map(|[time]| time).collect();
                match (target.property(), bone) {
                    (Property::Rotation, _) => {
                        let track = Track::new(times, floats(&sampler.output(), &blob)?)?;
                        clip.turns[bone as usize] = Some(track);
                    }
                    (Property::Translation, Bone::Hips) => {
                        clip.hips = Some(Track::new(times, floats(&sampler.output(), &blob)?)?);
                    }
                    _ => return Err(damaged()),
                }
            }
            clips.insert(animation.name().ok_or_else(damaged)?.to_owned(), clip);
        }
        Ok(Self { offsets, clips })
    }

    fn at(&self, id: &str, seconds: f32) -> Option<Moment> {
        let clip = self.clips.get(id)?;
        let mut turned = [Mat4::IDENTITY; BONES];
        let mut heads = [Vec3::ZERO; BONES];
        let mut rest = [Vec3::ZERO; BONES];
        let hips = clip.hips.as_ref().map_or(Vec3::UP, |track| track.at(seconds).into());
        for bone in Bone::ALL {
            let index = bone as usize;
            let own = clip.turns[index].as_ref().map_or(Mat4::IDENTITY, |track| {
                let turn = track.at(seconds);
                let length = turn.iter().map(|part| part * part).sum::<f32>().sqrt();
                Mat4::of_quaternion(turn.map(|part| part / length))
            });
            let Some(parent) = bone.parent().map(|parent| parent as usize) else {
                turned[index] = own;
                continue;
            };
            turned[index] = turned[parent] * own;
            rest[index] = rest[parent] + self.offsets[index];
            heads[index] = match bone {
                Bone::Hips => hips,
                _ => heads[parent] + turned[parent].vector(self.offsets[index]),
            };
        }
        let rise = |foot: Bone| heads[foot as usize].y - rest[foot as usize].y;
        let rise = FEET.map(rise).into_iter().fold(f32::INFINITY, f32::min);
        Some(Moment { turned, hips, rise })
    }
}

impl<const N: usize> Track<N> {
    fn new(times: Vec<f32>, values: Vec<[f32; N]>) -> Result<Self, LoadError> {
        let rises = times.windows(2).all(|pair| pair[0] < pair[1]);
        if times.is_empty() || times.len() != values.len() || !rises {
            return Err(damaged());
        }
        Ok(Self { times, values })
    }

    /// In a straight line between two moments. The file keeps neighbouring turns on the same side,
    /// and at thirty moments a second they are so close that this is as good as an arc.
    fn at(&self, seconds: f32) -> [f32; N] {
        let next = self.times.partition_point(|time| *time <= seconds);
        let before = next.saturating_sub(1);
        let next = next.min(self.times.len() - 1);
        let (from, to) = (self.times[before], self.times[next]);
        let share = if to > from { ((seconds - from) / (to - from)).clamp(0.0, 1.0) } else { 0.0 };
        let (a, b) = (self.values[before], self.values[next]);
        std::array::from_fn(|index| a[index] + (b[index] - a[index]) * share)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_holds_every_movement() {
        assert_eq!(MOVEMENTS.clips.len(), Movement::all().len());
        let hips = MOVEMENTS.offsets[Bone::Hips as usize];
        assert_eq!(hips, Vec3::UP);
        for movement in Movement::all() {
            let clip = &MOVEMENTS.clips[&movement.id];
            let tracks = clip.turns.iter().flatten().map(|track| &track.times);
            let ends = tracks.chain(clip.hips.as_ref().map(|track| &track.times));
            for times in ends {
                assert_eq!(times[0], 0.0, "{}", movement.id);
                let end = times.last().unwrap();
                assert!((end - movement.seconds).abs() < 0.001, "{}: {end}", movement.id);
            }
            for playing in [0.0, 0.31, movement.seconds, f32::NAN] {
                let moment = at(movement, playing).unwrap();
                assert!(moment.hips.is_finite() && moment.rise.is_finite());
                for turned in moment.turned {
                    assert!(turned.is_finite() && !turned.mirrors(), "{}", movement.id);
                }
            }
        }
    }

    #[test]
    fn between_two_moments_lies_the_middle() {
        let track = Track::new(vec![0.0, 0.5, 1.0], vec![[0.0], [1.0], [5.0]]).unwrap();
        let places = [-1.0, 0.0, 0.25, 0.5, 0.75, 1.0, 9.0].map(|time| track.at(time)[0]);
        assert_eq!(places, [0.0, 0.0, 0.5, 1.0, 3.0, 5.0, 5.0]);
        assert!(Track::<1>::new(Vec::new(), Vec::new()).is_err());
        assert!(Track::new(vec![0.0, 0.0], vec![[0.0], [1.0]]).is_err());
        assert!(Track::new(vec![0.0], vec![[0.0], [1.0]]).is_err());
    }
}
