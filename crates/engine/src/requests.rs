//! What the tools of the [`TOOL_JOBS`](asset::TOOL_JOBS) read: the parameters of a job, checked and
//! with absolute paths.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use lp_core::material::{self, Metal, Piece};
use lp_core::rig::{self, Joint, Joints};
use lp_core::{ErrorKind, JobError, ParamValue, asset};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::errors::{error, invalid};
use crate::outputs;

/// Used if the job does not say how many shapes it wants, which only matters for `pieces`.
const DEFAULT_PIECES: i64 = 8;
/// Metres that a material may cover before it repeats.
const SIZE: RangeInclusive<f64> = 0.001..=100.0;

#[derive(Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Request {
    Prepare(Prepare),
    Rig(Rig),
    Finish(FinishMaterial),
    Pieces(MakePieces),
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Prepare {
    model: PathBuf,
    output: PathBuf,
    name: String,
    size: f64,
    size_axis: SizeAxis,
    tilt: f64,
    turn: i64,
    pivot: Pivot,
    grid: f64,
    triangles: i64,
    levels: i64,
    collision: Collision,
    pieces: i64,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Rig {
    model: PathBuf,
    name: String,
    /// By the ids of the joints.
    joints: BTreeMap<&'static str, [f32; 3]>,
    softness: f64,
    output: PathBuf,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct FinishMaterial {
    base_color: PathBuf,
    normal: PathBuf,
    height: PathBuf,
    roughness: PathBuf,
    occlusion: PathBuf,
    name: String,
    size: f64,
    relief: f64,
    gloss: f64,
    metal: Metal,
    output: PathBuf,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct MakePieces {
    name: String,
    grid: f64,
    height: f64,
    thickness: f64,
    pivot: PiecePivot,
    pieces: Vec<&'static str>,
    wall_base_color: PathBuf,
    wall_normal: PathBuf,
    wall_orm: PathBuf,
    wall_size: f64,
    /// Nothing for the floor means the material of the walls.
    floor_base_color: Option<PathBuf>,
    floor_normal: Option<PathBuf>,
    floor_orm: Option<PathBuf>,
    floor_size: Option<f64>,
    output: PathBuf,
}

/// The files of one finished material.
struct Surface {
    base_color: PathBuf,
    normal: PathBuf,
    orm: PathBuf,
    size: f64,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SizeAxis {
    Height,
    Longest,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Pivot {
    Bottom,
    Center,
    Corner,
    Keep,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PiecePivot {
    Corner,
    Center,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Collision {
    None,
    Box,
    Hull,
    Pieces,
}

impl Request {
    pub fn read(
        workflow: &str,
        params: &BTreeMap<String, ParamValue>,
        library: &Path,
        output: PathBuf,
    ) -> Result<Self, JobError> {
        let params = |of| Params { values: params, library, of };
        match workflow {
            asset::PREPARE => Prepare::read(&params("model"), output).map(Self::Prepare),
            rig::RIG => Rig::read(&params("character"), output).map(Self::Rig),
            material::FINISH => FinishMaterial::read(&params("material"), output).map(Self::Finish),
            material::PIECES => MakePieces::read(&params("pieces"), output).map(Self::Pieces),
            _ => Err(invalid(format!("There is no workflow called \"{workflow}\"."))),
        }
    }

    /// The program in `python/tools`.
    pub fn tool(&self) -> &'static str {
        match self {
            Self::Prepare(_) => "prepare",
            Self::Rig(_) => "rig",
            Self::Finish(_) => "finish_material",
            Self::Pieces(_) => "make_pieces",
        }
    }

    /// The files that the tool has to make, without their extensions.
    pub fn outputs(&self) -> &'static [&'static str] {
        match self {
            Self::Prepare(_) | Self::Rig(_) => &["model"],
            Self::Finish(_) => {
                &[material::BASE_COLOR, material::NORMAL, material::ORM, material::HEIGHT]
            }
            Self::Pieces(_) => &["sample", "pieces"],
        }
    }
}

impl Prepare {
    fn read(params: &Params, output: PathBuf) -> Result<Self, JobError> {
        let model = params.file(
            "model",
            "Choose a 3D model first.",
            "The 3D model is no longer in the library. Choose another one.",
        )?;
        let collision = params.choice("collision")?;
        let pieces = match collision {
            Collision::Pieces => params.int("pieces", 1..=64)?,
            _ => DEFAULT_PIECES,
        };
        // Jobs that were saved before these settings existed have none.
        let or_zero = |name, range| match params.values.contains_key(name) {
            true => params.float(name, range),
            false => Ok(0.0),
        };
        let tilt = or_zero("tilt", -90.0..=90.0)?;
        let grid = or_zero("grid", 0.0..=100.0)?;
        Ok(Self {
            model,
            output,
            name: asset::file_name(params.text("name")?),
            size: params.float("size", 0.001..=1000.0)?,
            size_axis: params.choice("size_axis")?,
            tilt,
            turn: params.int("turn", -360..=360)?,
            pivot: params.choice("pivot")?,
            grid,
            triangles: params.int("triangles", 4..=5_000_000)?,
            levels: params.int("levels", 1..=4)?,
            collision,
            pieces,
        })
    }
}

impl Rig {
    fn read(params: &Params, output: PathBuf) -> Result<Self, JobError> {
        let model = params.file(
            "model",
            "Make a character ready for games first.",
            "The model of this character is no longer in the library. Make it ready for games again.",
        )?;
        let joints = Joints::from_text(params.text("joints")?).ok_or_else(|| {
            invalid("Some joints have no place. Find the joints again, then make the skeleton.")
        })?;
        Ok(Self {
            model,
            name: asset::file_name(params.text("name")?),
            joints: Joint::ALL.map(|joint| (joint.id(), joints.get(joint))).into(),
            softness: params.float("softness", 0.0..=1.0)?,
            output,
        })
    }
}

impl FinishMaterial {
    fn read(params: &Params, output: PathBuf) -> Result<Self, JobError> {
        let map = |name| {
            params.file(
                name,
                "Make the maps of a texture first.",
                "A map of this texture is no longer in the library. Make the maps again.",
            )
        };
        Ok(Self {
            base_color: map(material::BASE_COLOR)?,
            normal: map(material::NORMAL)?,
            height: map(material::HEIGHT)?,
            roughness: map(material::ROUGHNESS)?,
            occlusion: map(material::OCCLUSION)?,
            name: asset::file_name(params.text("name")?),
            size: params.float("size", SIZE)?,
            relief: params.float("relief", 0.0..=4.0)?,
            gloss: params.float("gloss", -1.0..=1.0)?,
            metal: params.choice("metal")?,
            output,
        })
    }
}

impl MakePieces {
    fn read(params: &Params, output: PathBuf) -> Result<Self, JobError> {
        let wall = Surface::read(params, "wall")?;
        let has_floor = match params.values.get("floor_base_color") {
            None => false,
            Some(ParamValue::Text(file)) => !file.is_empty(),
            Some(_) => true,
        };
        let floor = has_floor.then(|| Surface::read(params, "floor")).transpose()?;
        let (floor_base_color, floor_normal, floor_orm, floor_size) = match floor {
            Some(f) => (Some(f.base_color), Some(f.normal), Some(f.orm), Some(f.size)),
            None => (None, None, None, None),
        };
        Ok(Self {
            name: asset::file_name(params.text("name")?),
            grid: params.float("grid", 0.5..=20.0)?,
            height: params.float("height", 1.0..=20.0)?,
            thickness: params.float("thickness", 0.02..=2.0)?,
            pivot: params.choice("pivot")?,
            pieces: pieces(params.text("pieces")?)?,
            wall_base_color: wall.base_color,
            wall_normal: wall.normal,
            wall_orm: wall.orm,
            wall_size: wall.size,
            floor_base_color,
            floor_normal,
            floor_orm,
            floor_size,
            output,
        })
    }
}

impl Surface {
    /// `part` is `wall` or `floor`.
    fn read(params: &Params, part: &str) -> Result<Self, JobError> {
        let file = |map| {
            params.file(
                &format!("{part}_{map}"),
                &format!("Choose a finished material for the {part}s first."),
                &format!(
                    "A file of the {part} material is no longer in the library. Finish that \
                     material again, or choose another one."
                ),
            )
        };
        Ok(Self {
            base_color: file(material::BASE_COLOR)?,
            normal: file(material::NORMAL)?,
            orm: file(material::ORM)?,
            size: params.float(&format!("{part}_size"), SIZE)?,
        })
    }
}

/// The ids in a list separated by commas, each once.
fn pieces(list: &str) -> Result<Vec<&'static str>, JobError> {
    let mut pieces = vec![];
    for id in list.split(',').map(str::trim).filter(|id| !id.is_empty()) {
        let piece = Piece::from_id(id).ok_or_else(|| {
            invalid(format!("There is no piece called \"{id}\". Choose the pieces again."))
        })?;
        if !pieces.contains(&piece.id()) {
            pieces.push(piece.id());
        }
    }
    if pieces.is_empty() {
        return Err(invalid("Choose at least one piece."));
    }
    Ok(pieces)
}

/// Reads typed values and explains what is wrong with the others.
struct Params<'a> {
    values: &'a BTreeMap<String, ParamValue>,
    library: &'a Path,
    /// What the settings belong to.
    of: &'static str,
}

impl<'a> Params<'a> {
    fn get(&self, name: &str) -> Result<&'a ParamValue, JobError> {
        self.values.get(name).ok_or_else(|| {
            invalid(format!(
                "The setting \"{name}\" is missing. Open the settings of the {} and start again.",
                self.of
            ))
        })
    }

    fn text(&self, name: &str) -> Result<&'a str, JobError> {
        match self.get(name)? {
            ParamValue::Text(text) => Ok(text),
            _ => Err(wrong_type(name)),
        }
    }

    /// A file of the library, given relative to it.
    fn file(&self, name: &str, not_chosen: &str, gone: &str) -> Result<PathBuf, JobError> {
        let file = self.text(name)?;
        if file.is_empty() {
            return Err(invalid(not_chosen));
        }
        outputs::file_inside(self.library, Path::new(file))
            .map_err(|e| error(ErrorKind::InvalidWorkflow, gone, Some(format!("{file}: {e}"))))
    }

    fn int(&self, name: &str, range: RangeInclusive<i64>) -> Result<i64, JobError> {
        match self.get(name)? {
            ParamValue::Int(value) => in_range(name, *value, range),
            _ => Err(wrong_type(name)),
        }
    }

    fn float(&self, name: &str, range: RangeInclusive<f64>) -> Result<f64, JobError> {
        match self.get(name)? {
            ParamValue::Float(value) => in_range(name, *value, range),
            ParamValue::Int(value) => in_range(name, *value as f64, range),
            _ => Err(wrong_type(name)),
        }
    }

    fn choice<T: DeserializeOwned>(&self, name: &str) -> Result<T, JobError> {
        let text = self.text(name)?;
        serde_json::from_value(text.into()).map_err(|e| {
            let message = format!("The setting \"{name}\" cannot be \"{text}\". Choose another.");
            error(ErrorKind::InvalidWorkflow, message, Some(e.to_string()))
        })
    }
}

fn wrong_type(name: &str) -> JobError {
    invalid(format!("The value for \"{name}\" has the wrong type."))
}

fn in_range<T: PartialOrd + std::fmt::Display>(
    name: &str,
    value: T,
    range: RangeInclusive<T>,
) -> Result<T, JobError> {
    if range.contains(&value) {
        return Ok(value);
    }
    let (least, most) = range.into_inner();
    Err(invalid(format!("The setting \"{name}\" must be between {least} and {most}.")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn text(value: &str) -> ParamValue {
        ParamValue::Text(value.into())
    }

    fn map<const N: usize>(params: [(&str, ParamValue); N]) -> BTreeMap<String, ParamValue> {
        params.map(|(name, value)| (name.to_owned(), value)).into()
    }

    fn model_params() -> BTreeMap<String, ParamValue> {
        map([
            ("model", text("2026-12/1-model.glb")),
            ("name", text("Rusty lantern")),
            ("size", ParamValue::Int(2)),
            ("size_axis", text("height")),
            ("turn", ParamValue::Int(-90)),
            ("pivot", text("bottom")),
            ("triangles", ParamValue::Int(20_000)),
            ("levels", ParamValue::Int(4)),
            ("collision", text("box")),
        ])
    }

    fn rig_params() -> BTreeMap<String, ParamValue> {
        let joints = Joints::new(|joint| [0.5, joint as usize as f32, -0.25]);
        map([
            ("model", text("2026-12/1-model.glb")),
            ("name", text("Old Knight")),
            ("joints", text(&joints.to_text())),
            ("softness", ParamValue::Float(0.5)),
        ])
    }

    fn material_params() -> BTreeMap<String, ParamValue> {
        map([
            ("base_color", text("a.png")),
            ("normal", text("b.png")),
            ("height", text("c.png")),
            ("roughness", text("d.png")),
            ("occlusion", text("e.png")),
            ("name", text("Old brick")),
            ("size", ParamValue::Float(2.0)),
            ("relief", ParamValue::Int(1)),
            ("gloss", ParamValue::Float(-0.5)),
            ("metal", text("grey_parts")),
        ])
    }

    fn piece_params() -> BTreeMap<String, ParamValue> {
        map([
            ("name", text("House")),
            ("grid", ParamValue::Int(2)),
            ("height", ParamValue::Float(3.0)),
            ("thickness", ParamValue::Float(0.2)),
            ("pivot", text("corner")),
            ("pieces", text("wall, doorway,floor,wall,")),
            ("wall_base_color", text("a.png")),
            ("wall_normal", text("b.png")),
            ("wall_orm", text("c.png")),
            ("wall_size", ParamValue::Float(2.0)),
        ])
    }

    /// A library with a few files, and a file next to it.
    fn library() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("library");
        std::fs::create_dir_all(library.join("2026-12")).unwrap();
        for file in ["2026-12/1-model.glb", "a.png", "b.png", "c.png", "d.png", "e.png"] {
            std::fs::write(library.join(file), "").unwrap();
        }
        std::fs::write(dir.path().join("secret.glb"), "").unwrap();
        std::os::unix::fs::symlink(dir.path(), library.join("link")).unwrap();
        dir
    }

    fn read(
        workflow: &str,
        params: &BTreeMap<String, ParamValue>,
        dir: &tempfile::TempDir,
    ) -> Result<Value, JobError> {
        let library = dir.path().join("library");
        let request = Request::read(workflow, params, &library, "/out".into())?;
        Ok(serde_json::to_value(&request).unwrap())
    }

    /// Each change makes the parameters fail with a message that contains the text.
    fn assert_refused(
        workflow: &str,
        params: &BTreeMap<String, ParamValue>,
        changes: &[(&str, ParamValue, &str)],
    ) {
        let dir = library();
        for (name, value, expected) in changes {
            let mut params = params.clone();
            params.insert((*name).into(), value.clone());
            let error = read(workflow, &params, &dir).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidWorkflow);
            assert!(error.message.contains(expected), "{name}: {}", error.message);
        }
        for name in params.keys() {
            let mut params = params.clone();
            params.remove(name);
            let message = read(workflow, &params, &dir).unwrap_err().message;
            assert!(message.contains(name), "{name}: {message}");
        }
    }

    fn absolute(value: &Value, file: &str) -> bool {
        value.as_str().is_some_and(|path| path.starts_with('/') && path.ends_with(file))
    }

    #[test]
    fn a_model_becomes_a_request_or_an_explanation() {
        let dir = library();
        let request = read(asset::PREPARE, &model_params(), &dir).unwrap();
        assert_eq!((&request["size"], &request["name"]), (&json!(2.0), &json!("rusty_lantern")));
        assert!(absolute(&request["model"], "/1-model.glb"));
        assert_eq!(request["size_axis"], "height");
        assert_eq!((&request["collision"], &request["pieces"]), (&json!("box"), &json!(8)));
        // A job from before there were a grid and a tilt.
        assert_eq!((&request["grid"], &request["tilt"]), (&json!(0.0), &json!(0.0)));
        let mut params = model_params();
        params.insert("grid".into(), ParamValue::Float(0.5));
        params.insert("tilt".into(), ParamValue::Float(-12.5));
        params.insert("pivot".into(), text("corner"));
        let request = read(asset::PREPARE, &params, &dir).unwrap();
        assert_eq!((&request["grid"], &request["pivot"]), (&json!(0.5), &json!("corner")));
        assert_eq!(request["tilt"], -12.5);

        let outside = dir.path().join("secret.glb").to_string_lossy().into_owned();
        assert_refused(
            asset::PREPARE,
            &model_params(),
            &[
                ("model", text(""), "Choose a 3D model"),
                ("model", text("../secret.glb"), "no longer in the library"),
                ("model", text("link/secret.glb"), "no longer in the library"),
                ("model", text(&outside), "no longer in the library"),
                ("model", text("2026-12"), "no longer in the library"),
                ("size", ParamValue::Float(f64::NAN), "between 0.001 and 1000"),
                ("size", text("2"), "\"size\""),
                ("grid", ParamValue::Float(-1.0), "between 0 and 100"),
                ("tilt", ParamValue::Float(90.5), "between -90 and 90"),
                ("tilt", ParamValue::Float(f64::NAN), "between -90 and 90"),
                ("tilt", text("5"), "\"tilt\""),
                ("levels", ParamValue::Int(5), "between 1 and 4"),
                ("triangles", ParamValue::Float(9.5), "\"triangles\""),
                ("pivot", text("top"), "\"top\""),
                // Now the number of pieces matters, and it is missing.
                ("collision", text("pieces"), "\"pieces\""),
            ],
        );
    }

    #[test]
    fn a_character_becomes_a_request_or_an_explanation() {
        let dir = library();
        let request = read(rig::RIG, &rig_params(), &dir).unwrap();
        let keys: Vec<&String> = request.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["joints", "model", "name", "output", "softness"]);
        assert!(absolute(&request["model"], "/1-model.glb"));
        assert_eq!((&request["name"], &request["softness"]), (&json!("old_knight"), &json!(0.5)));
        assert_eq!(request["joints"].as_object().unwrap().len(), Joint::ALL.len());
        assert_eq!(request["joints"]["left_shoulder"], json!([0.5, 4.0, -0.25]));

        let whole = rig_params()["joints"].clone();
        let ParamValue::Text(whole) = whole else { panic!() };
        let one_less = whole.rsplit_once(';').unwrap().0;
        assert_refused(
            rig::RIG,
            &rig_params(),
            &[
                ("model", text(""), "ready for games first"),
                ("model", text("../secret.glb"), "no longer in the library"),
                ("model", text("link/secret.glb"), "no longer in the library"),
                ("joints", text(one_less), "Some joints have no place"),
                ("joints", text(""), "Some joints have no place"),
                ("joints", ParamValue::Int(1), "\"joints\""),
                ("softness", ParamValue::Float(1.5), "between 0 and 1"),
                ("softness", ParamValue::Float(-0.1), "between 0 and 1"),
                ("softness", ParamValue::Float(f64::NAN), "between 0 and 1"),
            ],
        );
    }

    #[test]
    fn a_material_becomes_a_request_or_an_explanation() {
        let dir = library();
        let request = read(material::FINISH, &material_params(), &dir).unwrap();
        let keys: Vec<&String> = request.as_object().unwrap().keys().collect();
        assert_eq!(keys.len(), 11, "{keys:?}");
        assert!(absolute(&request["occlusion"], "/e.png"));
        assert_eq!(
            (&request["name"], &request["metal"]),
            (&"old_brick".into(), &"grey_parts".into())
        );
        assert_eq!((&request["relief"], &request["output"]), (&json!(1.0), &json!("/out")));
        assert_refused(
            material::FINISH,
            &material_params(),
            &[
                ("normal", text(""), "Make the maps"),
                ("height", text("link/secret.glb"), "Make the maps again"),
                ("size", ParamValue::Int(0), "between 0.001 and 100"),
                ("size", ParamValue::Int(101), "between 0.001 and 100"),
                ("relief", ParamValue::Float(4.5), "between 0 and 4"),
                ("gloss", ParamValue::Float(-1.5), "between -1 and 1"),
                ("metal", text("gold"), "\"gold\""),
            ],
        );
    }

    #[test]
    fn pieces_become_a_request_or_an_explanation() {
        let dir = library();
        let request = read(material::PIECES, &piece_params(), &dir).unwrap();
        assert_eq!(request["pieces"], json!(["wall", "doorway", "floor"]));
        assert_eq!((&request["name"], &request["grid"]), (&json!("house"), &json!(2.0)));
        assert!(absolute(&request["wall_orm"], "/c.png"));
        for key in ["floor_base_color", "floor_normal", "floor_orm", "floor_size"] {
            assert_eq!(request.as_object().unwrap().get(key), Some(&Value::Null), "{key}");
        }

        let mut params = piece_params();
        params.insert("floor_base_color".into(), text("d.png"));
        let message = read(material::PIECES, &params, &dir).unwrap_err().message;
        assert!(message.contains("floor_normal"), "{message}");
        for (name, value) in [("floor_normal", text("e.png")), ("floor_orm", text("a.png"))] {
            params.insert(name.into(), value);
        }
        params.insert("floor_size".into(), ParamValue::Float(3.0));
        let request = read(material::PIECES, &params, &dir).unwrap();
        assert!(absolute(&request["floor_base_color"], "/d.png"));
        assert_eq!(request["floor_size"], 3.0);

        assert_refused(
            material::PIECES,
            &piece_params(),
            &[
                ("grid", ParamValue::Float(0.4), "between 0.5 and 20"),
                ("height", ParamValue::Int(21), "between 1 and 20"),
                ("thickness", ParamValue::Float(0.01), "between 0.02 and 2"),
                ("pivot", text("bottom"), "\"bottom\""),
                ("pieces", text("wall,roof"), "no piece called \"roof\""),
                ("pieces", text(" , "), "at least one piece"),
                ("wall_orm", text(""), "for the walls"),
                ("wall_normal", text("gone.png"), "the wall material is no longer"),
                ("floor_base_color", text("gone.png"), "the floor material is no longer"),
                ("wall_size", ParamValue::Int(0), "\"wall_size\""),
            ],
        );
    }
}
