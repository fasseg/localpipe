//! What agents can say to each tool. The comments on the fields are what an agent reads, so they
//! say what a value does and what happens without it.

use lp_core::material::{Metal, Piece};
use lp_core::rig::Pose;
use lp_core::{ExportProfile, JobId};
use lp_viewport::Side;
use rmcp::schemars::{self, JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, de};

use crate::state::materials::{self, Detail, texture};
use crate::state::studio::{prepare, shape, skeleton};
use crate::state::workflow::Use;

/// Words of the protocol for values of the app.
macro_rules! words {
    ($name:ident => $target:ty { $($variant:ident => $value:expr),* $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),* }

        impl $name {
            pub fn value(self) -> $target {
                match self { $(Self::$variant => $value),* }
            }
        }
    };
}

words!(ObjectKind => prepare::Kind {
    Prop => prepare::Kind::Prop,
    Character => prepare::Kind::Character,
    BuildingPiece => prepare::Kind::Piece,
});
words!(PictureKind => Option<&'static str> {
    None => None,
    PersonPhoto => Some("photo-person"),
    PlacePhoto => Some("photo-scene"),
    ConceptArt => Some("concept-art"),
    Prop => Some("prop"),
    Character => Some("character-sheet"),
    BuildingPiece => Some("building-piece"),
    Sprite => Some("sprite"),
});
words!(Format => (u32, u32) {
    Square => crate::state::create::SHAPES[0].size,
    Portrait => crate::state::create::SHAPES[1].size,
    Landscape => crate::state::create::SHAPES[2].size,
    Wide => crate::state::create::SHAPES[3].size,
});
words!(How => Use {
    Change => Use::Change,
    Pose => Use::Pose,
    Depth => Use::Depth,
    Outline => Use::Outline,
});
words!(Quality => shape::Quality {
    Draft => shape::Quality::Draft,
    Standard => shape::Quality::Standard,
    Fine => shape::Quality::Fine,
});
words!(Sculptor => shape::Sculptor {
    Trellis2 => shape::Sculptor::Trellis,
    Pixal3d => shape::Sculptor::Pixal,
});
words!(Axis => prepare::Axis {
    Height => prepare::Axis::Height,
    Longest => prepare::Axis::Longest,
});
words!(Pivot => prepare::Pivot {
    Bottom => prepare::Pivot::Bottom,
    Center => prepare::Pivot::Center,
    Corner => prepare::Pivot::Corner,
    Keep => prepare::Pivot::Keep,
});
words!(Collision => prepare::Collision {
    None => prepare::Collision::None,
    Box => prepare::Collision::Box,
    Hull => prepare::Collision::Hull,
    Pieces => prepare::Collision::Pieces,
});
words!(Bend => skeleton::Bend {
    Stiff => skeleton::Bend::Stiff,
    Normal => skeleton::Bend::Normal,
    Soft => skeleton::Bend::Soft,
});
words!(Engine => ExportProfile {
    Godot => ExportProfile::Godot,
    Unity => ExportProfile::Unity,
    Unreal => ExportProfile::Unreal,
    Blender => ExportProfile::Blender,
});
words!(SurfaceKind => texture::Kind {
    Ground => texture::Kind::Ground,
    Wall => texture::Kind::Wall,
    Wood => texture::Kind::Wood,
    Metal => texture::Kind::Metal,
    Fabric => texture::Kind::Fabric,
    Rock => texture::Kind::Rock,
});
words!(Shine => Metal {
    None => Metal::None,
    All => Metal::All,
    GreyParts => Metal::GreyParts,
});
words!(KitPivot => materials::kit::Pivot {
    Corner => materials::kit::Pivot::Corner,
    Center => materials::kit::Pivot::Center,
});
words!(KitPiece => Piece {
    Wall => Piece::Wall,
    HalfWall => Piece::HalfWall,
    Doorway => Piece::Doorway,
    Archway => Piece::Archway,
    Window => Piece::Window,
    Post => Piece::Post,
    Floor => Piece::Floor,
    Stairs => Piece::Stairs,
    Ramp => Piece::Ramp,
});
words!(View => Side {
    Corner => Side::Corner,
    Front => Side::Front,
    Back => Side::Back,
    Left => Side::Left,
    Right => Side::Right,
    Top => Side::Top,
    Bottom => Side::Bottom,
});
words!(PoseName => Pose {
    Rest => Pose::Rest,
    ArmsDown => Pose::ArmsDown,
    ArmsUp => Pose::ArmsUp,
    Guard => Pose::Guard,
    Squat => Pose::Squat,
    Kick => Pose::Kick,
    Twist => Pose::Twist,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
pub enum Resolution {
    #[serde(rename = "1k")]
    Single,
    #[serde(rename = "2k")]
    Double,
}

impl Resolution {
    pub fn value(self) -> Detail {
        match self {
            Self::Single => Detail::Single,
            Self::Double => Detail::Double,
        }
    }
}

/// A result of localpipe or a file of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picture {
    Result(JobId),
    File(String),
}

impl<'de> Deserialize<'de> for Picture {
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        match serde_json::Value::deserialize(source)? {
            serde_json::Value::Number(id) if id.is_i64() => {
                Ok(Self::Result(id.as_i64().unwrap_or_default()))
            }
            // Models like to put numbers in quotes.
            serde_json::Value::String(text) => {
                Ok(text.trim().parse().map_or(Self::File(text), Self::Result))
            }
            other => Err(de::Error::custom(format!(
                "{other} is no picture. Give the id of a result, for example 12, or the path of a \
                 file, for example \"art/crate.png\""
            ))),
        }
    }
}

impl JsonSchema for Picture {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Picture".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": ["integer", "string"] })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Overview {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Lora {
    /// `file` from `overview`.
    pub file: String,
    /// Without it, the usual strength of this LoRA.
    #[schemars(range(min = -1, max = 2))]
    pub strength: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakePictures {
    /// What the picture shows, in English, one or two sentences. Say what is there, not what is
    /// missing. Put words that must be readable in quotes. `z_image` manages a few, `qwen_image`
    /// more.
    pub description: String,
    /// Adds words that suit this kind of picture. `prop`, `character` and `building_piece` make
    /// pictures that become good 3D models. Default: `none`.
    pub kind: Option<PictureKind>,
    /// About one megapixel in this shape. Default: what suits the kind.
    pub shape: Option<Format>,
    /// In pixels, instead of `shape`. Needs `height` too.
    #[schemars(range(min = 256, max = 2048))]
    pub width: Option<u32>,
    #[schemars(range(min = 256, max = 2048))]
    pub height: Option<u32>,
    /// Pictures to choose from. Default: 1.
    #[schemars(range(min = 1, max = 8))]
    pub count: Option<u32>,
    /// The same seed and settings give the same picture. Default: random.
    pub seed: Option<u64>,
    /// `z_image` (default: realistic, fast), `qwen_image` (more than a few readable words, slower),
    /// `flux` (fine detail), or a checkpoint from `overview`.
    pub model: Option<String>,
    /// Put their trigger words into the description.
    #[serde(default)]
    pub loras: Vec<Lora>,
    /// A picture to begin with: id of a result, or path of a file in the project.
    pub start_from: Option<Picture>,
    /// What to take from it. `change`: all of it, changed as far as `strength` says. `pose`,
    /// `depth`, `outline`: only that. Default: `change`. Use `edit_picture` to edit with words.
    pub how: Option<How>,
    /// For `change`: how much changes (default 0.6). Otherwise: how strictly it is followed
    /// (default 0.8).
    #[schemars(range(min = 0.1, max = 1))]
    pub strength: Option<f64>,
    /// Longest time to wait for the result. 0 returns at once. Default: 100.
    #[schemars(range(min = 0, max = 110))]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditPicture {
    /// 1 to 3 pictures: ids of results, or paths of files in the project. The first one is edited,
    /// the others can be used in it.
    #[schemars(length(min = 1, max = 3))]
    pub pictures: Vec<Picture>,
    /// What to do, in English, for example: Put the sword from picture 2 into her right hand. Keep
    /// everything else.
    pub instruction: String,
    /// Versions to choose from. Default: 1.
    #[schemars(range(min = 1, max = 8))]
    pub count: Option<u32>,
    /// Default: random.
    pub seed: Option<u64>,
    /// `qwen_image` or `flux`. Default: the one that is installed, `flux` if both are.
    pub model: Option<String>,
    /// Longest time to wait for the result. 0 returns at once. Default: 100.
    #[schemars(range(min = 0, max = 110))]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnlargePicture {
    /// Id of a result, or path of a file in the project.
    pub picture: Picture,
    /// What it shows. Only needed for a file.
    pub description: Option<String>,
    /// Longest time to wait for the result. 0 returns at once. Default: 100.
    #[schemars(range(min = 0, max = 110))]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakeGameAsset {
    /// The one object to make, in English: what it is, material, colours, wear. No scene and no
    /// background. A character carries nothing in the hands. Needed without `picture`. Example:
    /// wooden supply crate with iron corners, the word "AMMO" in white paint on the front.
    pub description: Option<String>,
    /// Start from this picture instead: id of a result, or path of a file in the project. It must
    /// show the whole object, best alone and at an angle.
    pub picture: Option<Picture>,
    /// `character` is for people and creatures that stand on two legs and gets a skeleton. Default:
    /// `prop`.
    pub kind: Option<ObjectKind>,
    /// Names the files, for example `ammo_crate`. Default: from the description.
    pub name: Option<String>,
    /// Real size in metres along `measure`. Default: prop 0.5, character 1.8, building piece 3.
    pub size_metres: Option<f64>,
    /// What `size_metres` measures. Default: prop `longest`, others `height`.
    pub measure: Option<Axis>,
    /// `draft`: 30 seconds, pale colours, to judge the shape. `standard` (default): 1 to 5 minutes,
    /// right for most games. `fine`: 3 to 25 minutes, for close-ups.
    pub quality: Option<Quality>,
    /// What makes the 3D model. `trellis2` (default): good for everything. `pixal3d`: stays closer
    /// to the picture, best for props with writing or small parts.
    pub model: Option<Sculptor>,
    /// What makes the picture: `z_image` (default), `flux`, or `qwen_image`, which is slower but
    /// best for more than a few readable words on the object.
    pub picture_model: Option<String>,
    /// Limit for the most detailed level. Default: prop 10000, building piece 20000, character
    /// 30000.
    #[schemars(range(min = 48, max = 5_000_000))]
    pub triangles: Option<u32>,
    /// Levels of detail, each with half the triangles of the one before. Default: 3.
    #[schemars(range(min = 1, max = 4))]
    pub levels: Option<u32>,
    /// Shapes for the physics: `hull` is one simple shape, `pieces` follows openings. Default: prop
    /// `hull`, building piece `pieces`, character `none`.
    pub collision: Option<Collision>,
    /// Default: the engine of the project, if its files show which one it is, otherwise `blender`,
    /// which is a plain GLB.
    pub engine: Option<Engine>,
    /// What a `character` can do, as ids of `movements` in `overview`. Default: idle, walk and run.
    pub movements: Option<Vec<String>>,
    /// Folder in the project. A new folder for this asset is made in it. Default: `assets`.
    pub folder: Option<String>,
    /// Replace an earlier export with this name. Default: false.
    #[serde(default)]
    pub replace: bool,
    /// Longest time to wait for the result. 0 returns at once. Default: 100.
    #[schemars(range(min = 0, max = 110))]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Make3dModel {
    /// The one object to make, in English, without a background. Needed without `picture`.
    pub description: Option<String>,
    /// Start from this picture or cut-out instead: id of a result, or path of a file in the
    /// project.
    pub picture: Option<Picture>,
    /// Default: that of the picture, otherwise `prop`.
    pub kind: Option<ObjectKind>,
    /// Default: from the description.
    pub name: Option<String>,
    /// `draft` (30 seconds), `standard` (default, 1 to 5 minutes) or `fine` (3 to 25 minutes).
    pub quality: Option<Quality>,
    /// `trellis2` (default) or `pixal3d`, which stays closer to the picture.
    pub model: Option<Sculptor>,
    /// `z_image` (default), `flux`, or `qwen_image` for more than a few readable words.
    pub picture_model: Option<String>,
    /// Longest time to wait for the result. 0 returns at once. Default: 100.
    #[schemars(range(min = 0, max = 110))]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrepareModel {
    /// Id of a `model`, or of a `prepared_model` to make it again with only the settings given here
    /// changed.
    pub model: JobId,
    pub name: Option<String>,
    /// Real size in metres along `measure`.
    pub size_metres: Option<f64>,
    pub measure: Option<Axis>,
    /// Degrees, applied before `turn`. More than 0 moves the top towards the front. For models that
    /// lean.
    #[schemars(range(min = -45, max = 45))]
    pub tilt: Option<i32>,
    /// Degrees around the upright axis, so that the front looks the right way.
    #[schemars(range(min = -360, max = 360))]
    pub turn: Option<i64>,
    /// The point that the engine places the model by. Default: `bottom`.
    pub pivot: Option<Pivot>,
    /// Stretches sides that nearly fit to whole steps of this grid. 0 for no grid.
    pub grid_metres: Option<f64>,
    #[schemars(range(min = 48, max = 5_000_000))]
    pub triangles: Option<u32>,
    /// Levels of detail.
    #[schemars(range(min = 1, max = 4))]
    pub levels: Option<u32>,
    pub collision: Option<Collision>,
    /// Most shapes for the collision `pieces`. Default: 8.
    #[schemars(range(min = 2, max = 32))]
    pub collision_pieces: Option<u32>,
    /// Longest time to wait for the result. 0 returns at once. Default: 100.
    #[schemars(range(min = 0, max = 110))]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddSkeleton {
    /// Id of a `prepared_model` of someone who stands on two legs, best in a T-pose.
    pub model: JobId,
    /// How gradually the surface bends at the joints. `stiff` for armour. Default: `normal`.
    pub bend: Option<Bend>,
    /// Longest time to wait for the result. 0 returns at once. Default: 100.
    #[schemars(range(min = 0, max = 110))]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakeMaterial {
    /// What the surface is made of, in English, for example: old red bricks with moss in the
    /// joints. Also needed with `picture`.
    pub description: String,
    /// A photo of the surface to work from: id of a result, or path of a file in the project.
    pub picture: Option<Picture>,
    /// Keep the photo and only make its edges fit, for one that is flat and evenly lit already.
    /// Default: false, which paints it anew without shadows and perspective.
    #[serde(default)]
    pub keep_photo: bool,
    pub surface: SurfaceKind,
    /// Default: from the description.
    pub name: Option<String>,
    /// Width in metres that one repeat covers. Default: 2 for ground, wall and rock, 1 for wood and
    /// metal, 0.5 for fabric.
    pub size_metres: Option<f64>,
    /// `1k` (default) takes about a minute, `2k` about 4 minutes.
    pub resolution: Option<Resolution>,
    /// `grey_parts` makes only bare grey areas metal. Default: that for metal, otherwise `none`.
    pub metal: Option<Shine>,
    /// Depth of the relief in percent. Default: 100.
    #[schemars(range(min = 0, max = 200))]
    pub relief: Option<i32>,
    /// More than 0 is shinier, less is duller. Default: 0.
    #[schemars(range(min = -100, max = 100))]
    pub gloss: Option<i32>,
    /// Repeat only to the left and right, for walls with a top and a bottom. Default: false.
    #[serde(default)]
    pub only_sideways: bool,
    /// Also export into this folder of the project.
    pub folder: Option<String>,
    /// Default: the engine of the project, otherwise `blender`.
    pub engine: Option<Engine>,
    /// Replace an earlier export with this name. Default: false.
    #[serde(default)]
    pub replace: bool,
    /// Longest time to wait for the result. 0 returns at once. Default: 100.
    #[schemars(range(min = 0, max = 110))]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakeBuildingPieces {
    /// Id of a `material` for the walls.
    pub walls: JobId,
    /// Id of a `material` for floors, stairs and ramps. Default: that of the walls.
    pub floors: Option<JobId>,
    /// Default: that of the walls.
    pub name: Option<String>,
    /// Width of one piece in metres. Default: 4.
    pub grid_metres: Option<f64>,
    /// Height of a storey in metres. Default: 3.
    pub height_metres: Option<f64>,
    /// Of the walls and floors, in metres. Default: 0.2.
    pub thickness_metres: Option<f64>,
    /// The point that the engine places a piece by. Default: `corner`.
    pub pivot: Option<KitPivot>,
    /// Default: all of them.
    pub pieces: Option<Vec<KitPiece>>,
    /// Also export into this folder of the project.
    pub folder: Option<String>,
    /// Default: the engine of the project, otherwise `blender`.
    pub engine: Option<Engine>,
    /// Replace an earlier export with this name. Default: false.
    #[serde(default)]
    pub replace: bool,
    /// Longest time to wait for the result. 0 returns at once. Default: 100.
    #[schemars(range(min = 0, max = 110))]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportAsset {
    /// Id of a `prepared_model`, `character`, `material` or `building_pieces`, or of a `picture`,
    /// `cut_out` or `texture`, which is copied as PNG.
    pub result: JobId,
    /// Folder in the project. It is made if it does not exist. Default: `assets`.
    pub folder: Option<String>,
    /// Default: the engine of the project, otherwise `blender`. Not used for pictures.
    pub engine: Option<Engine>,
    /// What a `character` can do, as ids of `movements` in `overview`. Default: idle, walk and run.
    /// An empty list exports only the skeleton.
    pub movements: Option<Vec<String>>,
    /// Only for pictures: name of the file. Others keep the name they were made with.
    pub name: Option<String>,
    /// Replace an earlier export. Default: false.
    #[serde(default)]
    pub replace: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Look {
    pub result: JobId,
    /// For 3D: where to look from. Default: `corner`, at an angle from the front.
    #[serde(default)]
    #[schemars(length(max = 6))]
    pub sides: Vec<View>,
    /// For a `character`: try its skeleton in this pose.
    pub pose: Option<PoseName>,
    /// For a `character`: an id of `movements` in `overview`, instead of a `pose`. Every picture
    /// shows six moments of it, from left to right and from top to bottom.
    pub movement: Option<String>,
    /// For 3D: level of detail to show, 0 is the finest. Default: 0.
    #[serde(default)]
    pub level: usize,
    /// For 3D: draw the collision shapes over the model. Default: false.
    #[serde(default)]
    pub collision: bool,
    /// For 3D: plain grey without colours, to judge the shape. Default: false.
    #[serde(default)]
    pub grey: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListResults {
    /// Default: 20.
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<usize>,
    /// Only results with these words in their title or description.
    pub search: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Wait {
    /// Id of the work, for example `w3f-1`.
    pub work: String,
    /// Longest time to wait. 0 only asks how far it is. Default: 100.
    #[schemars(range(min = 0, max = 110))]
    pub seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cancel {
    /// Id of the work, for example `w3f-1`.
    pub work: String,
}
