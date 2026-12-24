//! Materials for surfaces, and building pieces that are covered with them.
//!
//! A material goes through up to three jobs. One of the [`TEXTURES`] workflows makes a square
//! picture whose opposite edges fit together. One of the [`MAPS`] workflows works out from it how
//! the surface reflects light. [`FINISH`] applies what the user set and writes the files that
//! everything else uses. [`PIECES`] builds walls, floors and so on from finished materials.
//!
//! In every normal map of this app green points up in the picture, as in glTF, Godot, Unity and
//! Blender. Only the export for Unreal turns it around.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Job;

/// Workflows that make a texture. Their only output is `texture`.
///
/// `text_to_texture` starts from words, `photo_to_texture` paints the surface of a photo anew,
/// flat and without shadows, and `repair_texture` keeps a picture and only paints its edges again.
/// All of them have the switches `tile_x` and `tile_y`: whether the left and right edge, and the
/// upper and lower edge, fit together.
pub const TEXTURES: [&str; 3] = ["text_to_texture", "photo_to_texture", "repair_texture"];

/// Workflows that work out the maps of a texture, with the outputs [`BASE_COLOR`], [`NORMAL`],
/// [`HEIGHT`], [`ROUGHNESS`] and [`OCCLUSION`]. The second one doubles the size of the texture.
pub const MAPS: [&str; 2] = ["texture_to_maps", "texture_to_maps_2k"];

pub const BASE_COLOR: &str = "base_color";
pub const NORMAL: &str = "normal";
/// Grey, 16 bits. White is high.
pub const HEIGHT: &str = "height";
pub const ROUGHNESS: &str = "roughness";
pub const OCCLUSION: &str = "occlusion";
/// Occlusion in red, roughness in green and metal in blue.
pub const ORM: &str = "orm";

/// Workflow name of the job that finishes a material. It has no template in `workflows/`; its
/// parameters are:
///
/// | Name | Type | Meaning |
/// |---|---|---|
/// | `base_color`, `normal`, `height`, `roughness`, `occlusion` | text | The maps, relative to the library |
/// | `name` | text | Used for files; see [`asset::file_name`](crate::asset::file_name) |
/// | `size` | float | Metres that the texture covers before it repeats |
/// | `relief` | float | Strength of the normal map, see [`Look`] |
/// | `gloss` | float | See [`Look`] |
/// | `metal` | text | [`Metal`] |
///
/// Its outputs are [`BASE_COLOR`], [`NORMAL`], [`ORM`] and [`HEIGHT`].
pub const FINISH: &str = "finish_material";

/// Workflow name of the job that builds a set of pieces which fit together on a grid. It has no
/// template either; its parameters are:
///
/// | Name | Type | Meaning |
/// |---|---|---|
/// | `name` | text | Used for meshes and files |
/// | `grid` | float | Metres between two grid lines. A wall is that long, a floor that wide |
/// | `height` | float | Metres from one floor to the next |
/// | `thickness` | float | Metres, for walls and floors |
/// | `pivot` | text | `corner`: on a crossing of grid lines; `center`: in the middle of the piece, on the ground |
/// | `pieces` | text | Ids of [`Piece`], separated by commas |
/// | `wall_base_color`, `wall_normal`, `wall_orm` | text | Outputs of a [`FINISH`] job, relative to the library |
/// | `wall_size` | float | `size` of that job |
/// | `floor_base_color`, `floor_normal`, `floor_orm`, `floor_size` | | The same for floors, stairs and ramps. Without them, the walls' material is used |
///
/// Its outputs are `sample`, a GLB with a small building made of the pieces, and `pieces`, a GLB
/// with every piece side by side. In both, each piece is a node with a mesh called
/// `<name>_<piece>_LOD0`; collision shapes are `<name>_<piece>_COL_00` and so on.
pub const PIECES: &str = "make_pieces";

/// What the user sets while looking at a material. The preview and [`FINISH`] have to agree on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// 0 is flat, 1 leaves the normal map as it is. Red and green are multiplied by it before the
    /// direction gets its length of 1 back.
    pub relief: f32,
    /// From -1 to 1. Above 0, the roughness is multiplied by `1 - gloss`. Below 0, it moves
    /// towards 1: `roughness + (1 - roughness) * -gloss`.
    pub gloss: f32,
    pub metal: Metal,
}

impl Default for Look {
    fn default() -> Self {
        Self { relief: 1.0, gloss: 0.0, metal: Metal::None }
    }
}

impl Look {
    pub fn roughness(self, measured: f32) -> f32 {
        let rough =
            if self.gloss > 0.0 { 0.0 } else { (1.0 - measured) * -self.gloss.clamp(-1.0, 0.0) };
        (measured * (1.0 - self.gloss.clamp(0.0, 1.0)) + rough).clamp(0.0, 1.0)
    }
}

/// Which parts of a surface are bare metal. No model works this out reliably.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metal {
    #[default]
    None,
    All,
    /// Steel with rust or paint: what has a colour is no metal.
    GreyParts,
}

impl Metal {
    pub const ALL: [Self; 3] = [Self::None, Self::All, Self::GreyParts];

    pub fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::All => "all",
            Self::GreyParts => "grey_parts",
        }
    }

    /// How metallic a pixel is, from 0 to 1. `color` is what the picture stores, from 0 to 1.
    pub fn of(self, color: [f32; 3]) -> f32 {
        match self {
            Self::None => 0.0,
            Self::All => 1.0,
            Self::GreyParts => {
                let high = color.into_iter().fold(0.0, f32::max);
                let low = color.into_iter().fold(1.0, f32::min);
                let colourful = (high - low) / high.max(0.05);
                let step = ((colourful - 0.2) / 0.25).clamp(0.0, 1.0);
                1.0 - step * step * (3.0 - 2.0 * step)
            }
        }
    }
}

/// How high one step of the stairs is, about, in metres.
const STAIR: f64 = 0.18;
/// In degrees. Stairs and ramps are one grid step long.
pub const STEEPEST: f64 = 60.0;
/// In degrees. What the usual character of a game engine can walk up.
pub const WALKABLE: f64 = 45.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Piece {
    Wall,
    /// Half as long.
    HalfWall,
    Doorway,
    /// A doorway with a round top.
    Archway,
    Window,
    /// Stands where walls meet and hides the gap.
    Post,
    Floor,
    /// One grid step long and one storey high.
    Stairs,
    Ramp,
}

impl Piece {
    pub const ALL: [Self; 9] = [
        Self::Wall,
        Self::HalfWall,
        Self::Doorway,
        Self::Archway,
        Self::Window,
        Self::Post,
        Self::Floor,
        Self::Stairs,
        Self::Ramp,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Wall => "wall",
            Self::HalfWall => "half_wall",
            Self::Doorway => "doorway",
            Self::Archway => "archway",
            Self::Window => "window",
            Self::Post => "post",
            Self::Floor => "floor",
            Self::Stairs => "stairs",
            Self::Ramp => "ramp",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|piece| piece.id() == id)
    }

    /// How many degrees a character walks up on this piece, for a grid and a storey in metres.
    /// The tool builds nothing above [`STEEPEST`].
    pub fn slope(self, grid: f64, height: f64) -> Option<f64> {
        let run = match self {
            // The last step is level with the floor above.
            Self::Stairs => grid - grid / (height / STAIR).round().max(2.0),
            Self::Ramp => grid,
            _ => return None,
        };
        Some((height / run).atan().to_degrees())
    }
}

/// The file of a finished job for one of its outputs, relative to the library.
pub fn output<'a>(job: &'a Job, name: &str) -> Option<&'a Path> {
    let wanted = format!("{}-{name}", job.id);
    let matches = |path: &&'a Path| {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        // A file whose name was taken already has a number at the end.
        stem.strip_prefix(&wanted).is_some_and(|rest| {
            let number = rest.strip_prefix('-').unwrap_or(rest);
            rest.is_empty() || (rest != number && number.parse::<u32>().is_ok())
        })
    };
    job.outputs.iter().map(PathBuf::as_path).find(matches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gloss_moves_the_roughness_towards_both_ends() {
        let look = |gloss| Look { gloss, ..Look::default() };
        assert_eq!(look(0.0).roughness(0.4), 0.4);
        assert_eq!(look(1.0).roughness(0.4), 0.0);
        assert_eq!(look(-1.0).roughness(0.4), 1.0);
        assert!((look(0.5).roughness(0.4) - 0.2).abs() < 1e-6);
        assert!((look(-0.5).roughness(0.4) - 0.7).abs() < 1e-6);
    }

    #[test]
    fn grey_is_metal_and_rust_is_not() {
        assert_eq!(Metal::GreyParts.of([0.5, 0.5, 0.52]), 1.0);
        assert_eq!(Metal::GreyParts.of([0.6, 0.3, 0.1]), 0.0);
        assert_eq!(Metal::None.of([0.5; 3]), 0.0);
        assert_eq!(Metal::All.of([1.0, 0.8, 0.3]), 1.0);
    }

    #[test]
    fn an_output_is_found_by_its_name() {
        let job = |files: &[&str]| Job {
            id: 7,
            spec: crate::JobSpec {
                workflow: FINISH.into(),
                title: String::new(),
                params: Default::default(),
                loras: vec![],
                low_memory: false,
                written_prompt: None,
                preset: None,
                agent: None,
                training: None,
            },
            status: crate::JobStatus::Succeeded,
            created_at: 0,
            started_at: None,
            finished_at: None,
            error: None,
            outputs: files.iter().map(PathBuf::from).collect(),
            favourite: false,
            in_queue: false,
        };
        let files = job(&["2026-12/7-base_color.png", "2026-12/7-normal-2.png"]);
        assert_eq!(output(&files, BASE_COLOR), Some(Path::new("2026-12/7-base_color.png")));
        assert_eq!(output(&files, NORMAL), Some(Path::new("2026-12/7-normal-2.png")));
        assert_eq!(output(&files, "base"), None);
        assert_eq!(output(&job(&["2026-12/7-normal-map.png"]), NORMAL), None);
    }

    #[test]
    fn stairs_are_steeper_than_a_ramp() {
        assert_eq!(Piece::Wall.slope(4.0, 3.0), None);
        assert_eq!(Piece::Ramp.slope(3.0, 3.0).map(f64::round), Some(45.0));
        assert_eq!(Piece::Stairs.slope(3.0, 3.0).map(f64::round), Some(47.0));
        assert!(Piece::Stairs.slope(1.5, 3.0) > Some(STEEPEST));
    }

    #[test]
    fn ids_lead_back_to_their_piece() {
        for piece in Piece::ALL {
            assert_eq!(Piece::from_id(piece.id()), Some(piece));
        }
        assert_eq!(Piece::from_id("roof"), None);
    }
}
