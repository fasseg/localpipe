//! Movements that every character with a skeleton can play: `movements/movements.toml` lists them, and
//! `movements/movements.glb` holds them under the same ids.

use std::hash::{Hash, Hasher};
use std::sync::LazyLock;

use serde::Deserialize;

use crate::rig::Pose;

/// How long the end of a movement that happens once can be seen before it begins again.
const PAUSE: f32 = 0.8;
/// What a new user exports with a character.
pub const USUAL: [&str; 3] = ["idle", "walk", "run"];

#[derive(Debug, Deserialize)]
pub struct Movement {
    pub id: String,
    pub name: String,
    /// Movements of the same kind follow each other in the list.
    pub group: String,
    /// It goes on until something else happens, such as walking.
    pub loops: bool,
    pub seconds: f32,
}

static ALL: LazyLock<Vec<Movement>> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct File {
        movement: Vec<Movement>,
    }
    let file: File = toml::from_str(include_str!("../../../movements/movements.toml"))
        .expect("a test reads this file");
    file.movement
});

impl Movement {
    /// In the order in which they are shown.
    pub fn all() -> &'static [Self] {
        &ALL
    }

    pub fn find(id: &str) -> Option<&'static Self> {
        ALL.iter().find(|movement| movement.id == id)
    }

    /// The kinds of movements, each with its movements.
    pub fn groups() -> impl Iterator<Item = (&'static str, &'static [Self])> {
        ALL.chunk_by(|a, b| a.group == b.group).map(|group| (group[0].group.as_str(), group))
    }

    /// Which moment of the movement to show after it has been playing for some seconds. One that
    /// happens once is repeated after a pause.
    pub fn moment(&self, playing: f32) -> f32 {
        if !playing.is_finite() {
            return 0.0;
        }
        let round = if self.loops { self.seconds } else { self.seconds + PAUSE };
        playing.rem_euclid(round).min(self.seconds)
    }
}

impl PartialEq for Movement {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Movement {}

impl Hash for Movement {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

/// What a character does while it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Act {
    Pose(Pose),
    Movement(&'static Movement),
}

impl Default for Act {
    fn default() -> Self {
        Self::Pose(Pose::Rest)
    }
}

impl From<Pose> for Act {
    fn from(pose: Pose) -> Self {
        Self::Pose(pose)
    }
}

impl From<&'static Movement> for Act {
    fn from(movement: &'static Movement) -> Self {
        Self::Movement(movement)
    }
}

impl Act {
    /// Whether the character looks as it was made.
    pub fn is_rest(self) -> bool {
        self == Self::default()
    }

    /// Whether it changes with the time.
    pub fn moves(self) -> bool {
        matches!(self, Self::Movement(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_can_be_used() {
        let all = Movement::all();
        assert!(all.len() >= 50, "{}", all.len());
        for (index, movement) in all.iter().enumerate() {
            let Movement { id, name, seconds, .. } = movement;
            assert!(id.chars().all(|c| c.is_ascii_lowercase() || c == '_'), "{id}");
            assert!(!name.is_empty() && *seconds > 0.1, "{id}");
            let first = all.iter().position(|other| other.id == *id || other.name == *name);
            assert_eq!(first, Some(index), "{id} exists twice");
            assert_eq!(Movement::find(id), Some(movement));
        }
        for id in USUAL {
            assert!(Movement::find(id).is_some_and(|movement| movement.loops), "{id}");
        }
        assert_eq!(Movement::find("fly"), None);
    }

    #[test]
    fn every_kind_is_in_one_place() {
        let groups: Vec<_> = Movement::groups().collect();
        assert_eq!(
            groups.iter().map(|(_, group)| group.len()).sum::<usize>(),
            Movement::all().len()
        );
        for (index, (name, _)) in groups.iter().enumerate() {
            assert_eq!(groups.iter().position(|(other, _)| other == name), Some(index), "{name}");
        }
    }

    #[test]
    fn a_movement_begins_again() {
        let walk = Movement::find("walk").unwrap();
        let close = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} {b}");
        close(walk.moment(0.25), 0.25);
        close(walk.moment(3.0 * walk.seconds + 0.25), 0.25);
        let punch = Movement::find("punch").unwrap();
        close(punch.moment(punch.seconds + 0.5 * PAUSE), punch.seconds);
        close(punch.moment(punch.seconds + PAUSE + 0.1), 0.1);
        for wrong in [f32::NAN, f32::INFINITY] {
            close(walk.moment(wrong), 0.0);
        }
    }
}
