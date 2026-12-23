//! 3D models: the job that prepares one for games, and the engines it can be exported for.
//!
//! A model goes through two jobs, and characters through a third one ([`rig::RIG`]). The first one
//! makes it from a picture on the graphics card: `image_to_3d` or `image_to_3d_draft` with
//! TRELLIS.2, `image_to_3d_pixal` or `image_to_3d_pixal_draft` with Pixal3D ([`CAMERA_POSE`]).
//! [`PREPARE`] turns the result into a GLB with several levels of detail and collision shapes; it
//! runs on the CPU, next to jobs on the graphics card. Exporting is no job.
//!
//! In a prepared GLB the meshes are called `<name>_LOD0`, `<name>_LOD1`, ... from most to least
//! detailed and `<name>_COL_00`, `<name>_COL_01`, ... for collision shapes. All levels share their
//! textures. The size is in metres, Y points up and the front looks towards +Z.

use serde::{Deserialize, Serialize};

use crate::{material, rig};

/// Workflows whose models come out in the pose of the camera: leaning if the picture was taken from
/// above, and turned like in the picture. The engine side straightens them where it can.
pub const CAMERA_POSE: [&str; 2] = ["image_to_3d_pixal", "image_to_3d_pixal_draft"];

/// Workflow name of the job that makes a model ready for games. It has no template in
/// `workflows/`; its parameters are:
///
/// | Name | Type | Meaning |
/// |---|---|---|
/// | `model` | text | The GLB to start from, relative to the library |
/// | `name` | text | Used for meshes and files; see [`file_name`] |
/// | `size` | float | Metres along `size_axis` |
/// | `size_axis` | text | `height` or `longest` |
/// | `tilt` | float | Degrees around the left-right axis, -90 to 90, before `turn`. More than 0 moves the top to the front. Missing means 0 |
/// | `turn` | int | Degrees around the upright axis |
/// | `pivot` | text | `bottom`, `center`, `corner` (lowest corner to the left at the back) or `keep` |
/// | `grid` | float | Metres, 0 for none. Every side that is within a quarter of a multiple is stretched to it |
/// | `triangles` | int | Limit for the most detailed level |
/// | `levels` | int | Levels of detail, 1 to 4. Each has about half the triangles of the one before |
/// | `collision` | text | `none`, `box`, `hull` or `pieces` |
/// | `pieces` | int | Limit for the number of convex shapes with `pieces` |
pub const PREPARE: &str = "prepare_model";

/// The jobs that run in the tools instead of the engine.
pub const TOOL_JOBS: [&str; 4] = [PREPARE, rig::RIG, material::FINISH, material::PIECES];

pub fn is_tool_job(workflow: &str) -> bool {
    TOOL_JOBS.contains(&workflow)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportProfile {
    #[default]
    Godot,
    Unity,
    Unreal,
    /// Also for everything else that reads GLB.
    Blender,
}

impl ExportProfile {
    pub const ALL: [Self; 4] = [Self::Godot, Self::Unity, Self::Unreal, Self::Blender];

    pub fn name(self) -> &'static str {
        match self {
            Self::Godot => "Godot",
            Self::Unity => "Unity",
            Self::Unreal => "Unreal Engine",
            Self::Blender => "Blender",
        }
    }

    /// The new folder for a result of the tool job `workflow` that is called `name`.
    pub fn folder(self, workflow: &str, name: &str) -> String {
        // A material and the pieces covered with it often have the same name.
        let kind = match workflow {
            material::FINISH => "_material",
            material::PIECES => "_pieces",
            rig::RIG => "_character",
            _ => "",
        };
        let engine = match self {
            Self::Godot => "godot",
            Self::Unity => "unity",
            Self::Unreal => "unreal",
            Self::Blender => "blender",
        };
        format!("{name}{kind}_{engine}")
    }
}

/// Turns any text into a name that every game engine accepts: lower-case ASCII letters, digits and
/// underscores, starting with a letter, at most 40 characters.
pub fn file_name(text: &str) -> String {
    let mut name = String::new();
    for letter in text.chars() {
        if letter.is_ascii_alphanumeric() {
            name.push(letter.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('_') {
            name.push('_');
        }
    }
    let name = name.trim_start_matches(|c: char| !c.is_ascii_alphabetic());
    let name = name.get(..40).unwrap_or(name).trim_end_matches('_');
    if name.is_empty() { "model".into() } else { name.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_of_one_name_do_not_share_a_folder() {
        let folder = |workflow| ExportProfile::Unreal.folder(workflow, "old_bricks");
        assert_eq!(folder(PREPARE), "old_bricks_unreal");
        assert_eq!(folder(material::FINISH), "old_bricks_material_unreal");
        assert_eq!(folder(material::PIECES), "old_bricks_pieces_unreal");
        assert_eq!(folder(rig::RIG), "old_bricks_character_unreal");
    }

    #[test]
    fn names_work_in_every_game_engine() {
        assert_eq!(file_name("Rusty oil lantern, old"), "rusty_oil_lantern_old");
        assert_eq!(file_name("  2 x Kiste (groß)"), "x_kiste_gro");
        assert_eq!(file_name("宝箱"), "model");
        assert_eq!(file_name(""), "model");
        let long = file_name(&"stone wall ".repeat(10));
        assert!(long.len() <= 40 && !long.ends_with('_'), "{long}");
    }
}
