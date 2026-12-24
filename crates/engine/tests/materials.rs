//! Materials and building pieces: from a texture to the exported files, against the fake engine and
//! the fake tool, and once against the real tools if they are installed.

#[path = "support/harness.rs"]
#[allow(dead_code)]
mod harness;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use harness::{Backend, Project, spec};
use lp_core::api::{Command, Event, Export};
use lp_core::material::{self, Piece};
use lp_core::{ErrorKind, ExportProfile, Job, JobId, JobSpec, JobStatus, ParamValue};
use serde_json::{Value, json};

const MAPS: [&str; 5] = [
    material::BASE_COLOR,
    material::NORMAL,
    material::HEIGHT,
    material::ROUGHNESS,
    material::OCCLUSION,
];
const FINISHED: [&str; 4] =
    [material::BASE_COLOR, material::NORMAL, material::ORM, material::HEIGHT];

/// The fake engine does not look into the models, so each one is a single small file.
fn project() -> Project {
    let project = Project::with_models(&[
        ("comfy-tatami", &[("tatami.safetensors", b"tatami")]),
        ("real-esrgan", &[("esrgan.safetensors", b"esrgan")]),
    ]);
    project.model_file("tatami.safetensors", b"tatami");
    project.model_file("esrgan.safetensors", b"esrgan");
    project.change_settings(|settings| settings.start_engine_on_launch = false);
    project
}

fn job(workflow: &str, title: &str, params: &[(&str, ParamValue)]) -> JobSpec {
    let params = params.iter().map(|(name, value)| ((*name).to_owned(), value.clone())).collect();
    JobSpec { workflow: workflow.into(), params, ..spec(title) }
}

fn text(value: impl AsRef<str>) -> ParamValue {
    ParamValue::Text(value.as_ref().into())
}

/// The file of a job for one of its outputs, as the parameter of the next job.
fn output(job: &Job, name: &str) -> ParamValue {
    let file = material::output(job, name);
    text(file.unwrap_or_else(|| panic!("no {name}: {:?}", job.outputs)).to_string_lossy())
}

fn texture(seed: i64, tile_x: bool) -> JobSpec {
    let params = [
        ("prompt", text("brick wall")),
        ("seed", ParamValue::Int(seed)),
        ("tile_x", ParamValue::Bool(tile_x)),
        ("tile_y", ParamValue::Bool(true)),
    ];
    job(material::TEXTURES[0], "Brick", &params)
}

fn maps(workflow: &str, image: ParamValue) -> JobSpec {
    let flags = [("tile_x", ParamValue::Bool(true)), ("tile_y", ParamValue::Bool(false))];
    job(workflow, "Brick", &[("image", image), flags[0].clone(), flags[1].clone()])
}

fn finish(maps: &Job, name: &str) -> JobSpec {
    let mut params: Vec<(&str, ParamValue)> =
        MAPS.iter().map(|map| (*map, output(maps, map))).collect();
    params.extend([
        ("name", text(name)),
        ("size", ParamValue::Float(2.0)),
        ("relief", ParamValue::Float(1.5)),
        ("gloss", ParamValue::Float(0.25)),
        ("metal", text("none")),
    ]);
    job(material::FINISH, name, &params)
}

fn pieces(wall: &Job, floor: Option<&Job>, name: &str) -> JobSpec {
    let ids: Vec<&str> = Piece::ALL.iter().map(|piece| piece.id()).collect();
    let mut params = vec![
        ("name", text(name)),
        ("grid", ParamValue::Float(2.0)),
        ("height", ParamValue::Float(3.0)),
        ("thickness", ParamValue::Float(0.2)),
        ("pivot", text("corner")),
        ("pieces", text(ids.join(","))),
        ("wall_base_color", output(wall, material::BASE_COLOR)),
        ("wall_normal", output(wall, material::NORMAL)),
        ("wall_orm", output(wall, material::ORM)),
        ("wall_size", ParamValue::Float(2.0)),
    ];
    if let Some(floor) = floor {
        params.extend([
            ("floor_base_color", output(floor, material::BASE_COLOR)),
            ("floor_normal", output(floor, material::NORMAL)),
            ("floor_orm", output(floor, material::ORM)),
            ("floor_size", ParamValue::Float(4.0)),
        ]);
    }
    job(material::PIECES, name, &params)
}

async fn run(backend: &mut Backend, spec: JobSpec) -> Job {
    let id = backend.enqueue_spec(spec).await;
    backend.finished(id).await
}

async fn done(backend: &mut Backend, spec: JobSpec) -> Job {
    let job = run(backend, spec).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{:?}", job.error);
    job
}

/// The message of a job that failed.
async fn failure(backend: &mut Backend, spec: JobSpec) -> (ErrorKind, String) {
    let job = run(backend, spec).await;
    assert_eq!(job.status, JobStatus::Failed, "{:?}", job.outputs);
    assert!(job.outputs.is_empty());
    let error = job.error.unwrap();
    (error.kind, error.message)
}

fn assert_outputs(job: &Job, names: &[&str]) {
    let stems: Vec<String> = job
        .outputs
        .iter()
        .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    let expected: Vec<String> = names.iter().map(|name| format!("{}-{name}", job.id)).collect();
    assert_eq!(stems, expected);
    for name in names {
        assert!(material::output(job, name).is_some(), "{name}");
    }
}

/// The request that a result of the fake tool was made from.
fn request(project: &Project, job: &Job, name: &str) -> Value {
    let file = project.paths.library().join(material::output(job, name).unwrap());
    let content: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    content["request"].clone()
}

/// All files in the library except the database.
fn library_files(project: &Project) -> Vec<PathBuf> {
    let folders = std::fs::read_dir(project.paths.library()).unwrap().flatten();
    let files = folders.filter_map(|folder| std::fs::read_dir(folder.path()).ok()).flatten();
    files.map(|file| file.unwrap().path()).collect()
}

async fn export(backend: &mut Backend, job: JobId, folder: &Path) -> Export {
    let profile = ExportProfile::Godot;
    backend.send(Command::Export {
        job,
        profile,
        folder: folder.into(),
        movements: Vec::new(),
        replace: false,
    });
    backend
        .wait(|e| match e {
            Event::Exported { job: of, result, .. } if *of == job => Some(result.clone()),
            _ => None,
        })
        .await
}

fn sentence(export: Export) -> String {
    match export {
        Export::Failed(message) => message,
        other => panic!("the export did not fail: {other:?}"),
    }
}

/// The request that an export of the fake tool was made from. It is the last object in the file,
/// after the profile and the content of the model.
fn exported_request(folder: &Path, name: &str) -> Value {
    let content = std::fs::read_to_string(folder.join(format!("{name}.glb"))).unwrap();
    let start = content.rfind("{\"from\":").unwrap();
    serde_json::from_str::<Value>(&content[start..]).unwrap()["request"].clone()
}

#[tokio::test]
async fn a_texture_becomes_a_material_and_pieces() {
    let project = project();
    let games = tempfile::tempdir().unwrap();
    let mut backend = Backend::start(&project);

    let texture = done(&mut backend, texture(1, false)).await;
    assert_outputs(&texture, &["texture"]);
    let maps = done(&mut backend, maps(material::MAPS[0], output(&texture, "texture"))).await;
    // The colour comes first, the others by their names.
    assert_outputs(&maps, &["base_color", "height", "normal", "occlusion", "roughness"]);
    for name in MAPS {
        let file = project.paths.library().join(material::output(&maps, name).unwrap());
        assert_eq!(std::fs::read_to_string(file).unwrap(), format!("{name} of "));
    }
    // The texture of the library was staged for the engine.
    let loaded = project.requests();
    let loaded = loaded.iter().find(|line| line.starts_with("load ")).unwrap();
    assert!(loaded.ends_with(".png image of brick wall"), "{loaded}");

    let brick = done(&mut backend, finish(&maps, "Old Brick")).await;
    assert_outputs(&brick, &FINISHED);
    let sent = request(&project, &brick, material::ORM);
    let keys: Vec<&String> = sent.as_object().unwrap().keys().collect();
    let expected = [
        "base_color",
        "gloss",
        "height",
        "metal",
        "name",
        "normal",
        "occlusion",
        "output",
        "relief",
        "roughness",
        "size",
    ];
    assert_eq!(keys, expected);
    assert_eq!((&sent["name"], &sent["relief"]), (&json!("old_brick"), &json!(1.5)));
    assert!(sent["roughness"].as_str().unwrap().starts_with('/'), "{sent}");

    let house = done(&mut backend, pieces(&brick, None, "House")).await;
    assert_outputs(&house, &["sample", "pieces"]);
    let sent = request(&project, &house, "sample");
    assert_eq!(sent["pieces"].as_array().unwrap().len(), Piece::ALL.len());
    assert_eq!((&sent["floor_orm"], &sent["floor_size"]), (&Value::Null, &Value::Null));
    assert!(sent["wall_orm"].as_str().unwrap().ends_with("-orm.png"), "{sent}");
    let floored = done(&mut backend, pieces(&brick, Some(&brick), "Hall")).await;
    assert_eq!(request(&project, &floored, "pieces")["floor_size"], 4.0);

    let result = export(&mut backend, brick.id, games.path()).await;
    let folder = games.path().join("old_brick_material_godot");
    assert!(matches!(&result, Export::Done { folder: to, .. } if *to == folder), "{result:?}");
    let sent = exported_request(&folder, "old_brick");
    for name in FINISHED {
        let path = sent[name].as_str().unwrap();
        assert!(path.ends_with(&format!("{}-{name}.png", brick.id)), "{path}");
    }
    assert_eq!((&sent["size"], &sent["profile"]), (&json!(2.0), &json!("godot")));
    assert_eq!(sent.as_object().unwrap().len(), 8);
    assert_eq!(export(&mut backend, brick.id, games.path()).await, Export::Exists(folder));

    let result = export(&mut backend, house.id, games.path()).await;
    let folder = games.path().join("house_pieces_godot");
    assert!(matches!(&result, Export::Done { folder: to, .. } if *to == folder), "{result:?}");
    let sent = exported_request(&folder, "house");
    assert!(sent["model"].as_str().unwrap().ends_with(&format!("{}-pieces.glb", house.id)));
    assert_eq!((&sent["grid"], sent.as_object().unwrap().len()), (&json!(2.0), 5));

    // Deleting a result takes all its files, also if some are gone already.
    let library = project.paths.library();
    std::fs::remove_file(library.join(material::output(&brick, material::NORMAL).unwrap()))
        .unwrap();
    let message = sentence(export(&mut backend, brick.id, games.path()).await);
    assert!(message.contains("Finish the material again"), "{message}");
    let (kind, message) = failure(&mut backend, pieces(&brick, None, "ruin")).await;
    assert_eq!(kind, ErrorKind::InvalidWorkflow);
    assert!(message.contains("the wall material is no longer"), "{message}");

    let pieces_file = library.join(material::output(&house, "pieces").unwrap());
    std::fs::remove_file(pieces_file).unwrap();
    let message = sentence(export(&mut backend, house.id, games.path()).await);
    assert!(message.contains("Build the pieces again"), "{message}");

    let before = library_files(&project).len();
    backend.send(Command::DeleteResults(vec![brick.id, house.id]));
    let mut removed = 0;
    backend
        .wait(|e| {
            removed += usize::from(matches!(e, Event::JobRemoved(_)));
            (removed == 2).then_some(())
        })
        .await;
    // One file of each was gone before.
    assert_eq!(library_files(&project).len(), before - 3 - 1);
    // The pieces that were made from the deleted material stay.
    let result = export(&mut backend, floored.id, games.path()).await;
    assert!(matches!(result, Export::Done { .. }), "{result:?}");
    backend.shutdown().await;
}

#[tokio::test]
async fn several_outputs_are_saved_all_or_none() {
    let project = project();
    let games = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(project.paths.library()).unwrap();
    std::fs::write(project.paths.library().join("photo.png"), "photo").unwrap();
    let mut backend = Backend::start(&project);
    let with_prompt = |prompt: &str| {
        let mut spec = maps(material::MAPS[1], text("photo.png"));
        spec.params.insert("prompt".into(), text(prompt));
        spec
    };

    let (kind, message) = failure(&mut backend, with_prompt("no height")).await;
    assert_eq!(kind, ErrorKind::Other);
    assert!(message.contains("without a complete result"), "{message}");

    let (kind, message) = failure(&mut backend, with_prompt("oom")).await;
    assert_eq!(kind, ErrorKind::OutOfMemory);
    assert!(message.contains("in 1K"), "{message}");

    let files = library_files(&project);
    assert_eq!(files, Vec::<PathBuf>::new(), "nothing of a failed job stays");

    // Exporting what is not finished yet.
    let texture = done(&mut backend, texture(1, true)).await;
    let message = sentence(export(&mut backend, texture.id, games.path()).await);
    assert!(message.contains("Finish the material first"), "{message}");

    let maps = done(&mut backend, with_prompt("fine")).await;
    let before = library_files(&project).len();
    let (_, message) = failure(&mut backend, finish(&maps, "partial")).await;
    assert!(message.contains("without a result"), "{message}");
    let (_, message) = failure(&mut backend, finish(&maps, "crash")).await;
    assert!(message.contains("make the maps again"), "{message}");
    assert_eq!(library_files(&project).len(), before);

    let failed = run(&mut backend, finish(&maps, "fail")).await;
    let message = sentence(export(&mut backend, failed.id, games.path()).await);
    assert!(message.contains("Finish the material first"), "{message}");
    assert_eq!(std::fs::read_dir(games.path()).unwrap().count(), 0);
    backend.shutdown().await;
}

/// Small grey or flat maps that the real tools accept, with the height in 16 bits.
fn synthetic_maps(folder: &Path) -> BTreeMap<&'static str, ParamValue> {
    const EDGE: u32 = 64;
    std::fs::create_dir_all(folder).unwrap();
    let wave = |x: u32, y: u32| {
        let turn = |v: u32| (v as f32 / EDGE as f32 * std::f32::consts::TAU).sin();
        0.5 + 0.25 * turn(x) * turn(y)
    };
    MAPS.map(|name| {
        let file = folder.join(format!("{name}.png"));
        let grey = |x, y| image::Luma([(wave(x, y) * 255.0) as u8]);
        match name {
            material::BASE_COLOR => {
                image::RgbImage::from_fn(EDGE, EDGE, |x, _| image::Rgb([160, x as u8 * 2, 60]))
                    .save(&file)
            }
            material::NORMAL => {
                image::RgbImage::from_pixel(EDGE, EDGE, image::Rgb([128, 128, 255])).save(&file)
            }
            material::HEIGHT => image::ImageBuffer::from_fn(EDGE, EDGE, |x, y| {
                image::Luma([(wave(x, y) * 65535.0) as u16])
            })
            .save(&file),
            _ => image::GrayImage::from_fn(EDGE, EDGE, grey).save(&file),
        }
        .unwrap();
        (name, text(format!("synthetic/{name}.png")))
    })
    .into()
}

/// The project uses the Python programs and their environment of this checkout.
fn use_real_tools(project: &Project) -> bool {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let environment = source.join("runtime/venv-tools");
    let scripts = ["finish_material", "make_pieces", "export_material", "export_pieces"];
    let mut needed: Vec<PathBuf> =
        scripts.map(|tool| source.join(format!("python/tools/{tool}.py"))).into();
    needed.push(environment.join("bin/python"));
    if let Some(missing) = needed.iter().find(|path| !path.exists()) {
        eprintln!("skipped: {} is missing", missing.display());
        return false;
    }
    let own = project.paths.runtime().join("venv-tools");
    std::fs::remove_dir_all(&own).unwrap();
    std::os::unix::fs::symlink(environment, own).unwrap();
    std::os::unix::fs::symlink(source.join("python"), project.paths.root().join("python")).unwrap();
    true
}

#[tokio::test]
async fn the_real_tools_accept_what_the_backend_sends() {
    let project = project();
    if !use_real_tools(&project) {
        return;
    }
    let games = tempfile::tempdir().unwrap();
    let mut params: Vec<(&str, ParamValue)> =
        synthetic_maps(&project.paths.library().join("synthetic")).into_iter().collect();
    params.extend([
        ("name", text("Test brick")),
        ("size", ParamValue::Float(2.0)),
        ("relief", ParamValue::Float(1.0)),
        ("gloss", ParamValue::Float(0.0)),
        ("metal", text("grey_parts")),
    ]);
    let mut backend = Backend::start(&project);
    let brick = done(&mut backend, job(material::FINISH, "Test brick", &params)).await;
    assert_outputs(&brick, &FINISHED);
    let library = project.paths.library();
    for name in FINISHED {
        let file = library.join(material::output(&brick, name).unwrap());
        let map = image::open(file).unwrap();
        assert_eq!((map.width(), map.height()), (64, 64), "{name}");
    }
    let plain = done(&mut backend, pieces(&brick, None, "House")).await;
    assert_outputs(&plain, &["sample", "pieces"]);
    let floored = done(&mut backend, pieces(&brick, Some(&brick), "Hall")).await;

    for (job, name) in [(brick.id, "test_brick"), (plain.id, "house"), (floored.id, "hall")] {
        for profile in ExportProfile::ALL {
            let folder = games.path().to_owned();
            backend.send(Command::Export {
                job,
                profile,
                folder,
                movements: Vec::new(),
                replace: false,
            });
            let result = backend
                .wait(|e| match e {
                    Event::Exported { result, .. } => Some(result.clone()),
                    _ => None,
                })
                .await;
            let Export::Done { files, .. } = result else {
                panic!("{name} {profile:?}: {result:?}")
            };
            assert!(!files.is_empty() && files.iter().all(|file| file.is_file()), "{files:?}");
        }
    }
    backend.shutdown().await;
}
