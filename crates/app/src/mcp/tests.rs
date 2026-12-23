//! Talks to the server through the real protocol. Behind it are the real library of the engine
//! side and the simulated backend.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use image::{Rgb, RgbImage};
use lp_core::agent::{Answer as Heard, Ask};
use lp_core::{Catalog, JobStatus, ProjectPaths};
use lp_engine::agent::Library;
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, ContentBlock,
    Implementation, ProgressNotificationParam, ProtocolVersion,
};
use rmcp::service::{NotificationContext, RunningService};
use rmcp::{ClientHandler, ClientLifecycleMode, ClientServiceExt, RoleClient, serve_server};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::folders::Folders;
use super::shop::{Host, Reply, Shop, Told};
use super::{Server, tools};
use crate::demo::{self, Ready};

const READY: Ready =
    Ready { missing: &[], tools: true, problems: false, tick: Duration::from_millis(1) };

#[derive(Clone, Default)]
struct Agent {
    progress: Arc<Mutex<Vec<ProgressNotificationParam>>>,
}

impl ClientHandler for Agent {
    fn get_info(&self) -> ClientConfig {
        let about = Implementation::new("claude-code", "2.2.0");
        ClientConfig::new(ClientCapabilities::default(), about)
    }

    async fn on_progress(
        &self,
        progress: ProgressNotificationParam,
        _: NotificationContext<RoleClient>,
    ) {
        self.progress.lock().unwrap().push(progress);
    }
}

/// Changes what the server hears from the library.
type Twist = Arc<dyn Fn(&Ask, Told<Heard>) -> Told<Heard> + Send + Sync>;

struct Twisted {
    library: Library,
    twist: Twist,
}

impl Host for Twisted {
    fn ask(&self, ask: Ask) -> Reply<'_> {
        Box::pin(async move {
            let answer = self.library.ask(ask.clone()).await;
            (self.twist)(&ask, answer)
        })
    }
}

/// An agent in the folder of a game, with everything installed.
struct Bench {
    data: TempDir,
    game: TempDir,
    library: Library,
    agent: Agent,
    client: RunningService<RoleClient, Agent>,
}

impl Bench {
    async fn new() -> Self {
        Self::with(READY).await
    }

    async fn with(ready: Ready) -> Self {
        Self::twisted(ready, Arc::new(|_, answer| answer)).await
    }

    async fn twisted(ready: Ready, twist: Twist) -> Self {
        let data = demo::create_project().unwrap();
        let game = tempfile::tempdir().unwrap();
        std::fs::write(game.path().join("project.godot"), "").unwrap();
        let paths = ProjectPaths::new(data.path());
        let catalog = Catalog::load(&paths.catalog_file()).unwrap();
        let of_backend = paths.clone();
        let library = Library::with_backend(paths, Default::default(), move |link| {
            demo::run_ready(of_backend.clone(), catalog.clone(), link, ready.clone())
        });
        let agent = Agent::default();
        let client = connect(&data, &game, &library, twist, agent.clone()).await;
        Self { data, game, library, agent, client }
    }

    /// As if the agent had started its session again.
    async fn restart(&mut self) {
        let twist: Twist = Arc::new(|_, answer| answer);
        let agent = self.agent.clone();
        self.client = connect(&self.data, &self.game, &self.library, twist, agent).await;
    }

    async fn result(&self, tool: &str, arguments: Value) -> CallToolResult {
        let Value::Object(arguments) = arguments else { panic!("no object: {arguments}") };
        let request = CallToolRequestParams::new(tool.to_owned()).with_arguments(arguments);
        self.client.call_tool(request).await.unwrap()
    }

    /// Of a call that works.
    async fn call(&self, tool: &str, arguments: Value) -> Value {
        let result = self.result(tool, arguments.clone()).await;
        assert_ne!(result.is_error, Some(true), "{tool} {arguments}: {result:?}");
        let data = result.structured_content.expect("there is structured content");
        let text = text(&result.content[0]);
        assert_eq!(serde_json::from_str::<Value>(text).unwrap(), data, "both say the same");
        data
    }

    /// What is said about a mistake.
    async fn mistake(&self, tool: &str, arguments: Value) -> String {
        let result = self.result(tool, arguments.clone()).await;
        assert_eq!(result.is_error, Some(true), "{tool} {arguments}: {result:?}");
        assert_eq!(result.structured_content, None, "nothing was started");
        text(&result.content[0]).to_owned()
    }

    async fn picture(&self) -> i64 {
        let made = self.call("make_pictures", json!({ "description": "a barrel" })).await;
        id(&made, "picture")
    }

    fn in_game(&self, path: &str) -> PathBuf {
        self.game.path().canonicalize().unwrap().join(path)
    }
}

async fn connect(
    data: &TempDir,
    game: &TempDir,
    library: &Library,
    twist: Twist,
    agent: Agent,
) -> RunningService<RoleClient, Agent> {
    let paths = ProjectPaths::new(data.path());
    let folders = Folders::find(&[game.path().to_owned()], &paths).unwrap();
    let host = Arc::new(Twisted { library: library.clone(), twist });
    let server = Server::new(Shop::new(paths, folders, host).unwrap());
    let (here, there) = tokio::io::duplex(1 << 16);
    tokio::spawn(async move { serve_server(server, there).await.unwrap().waiting().await });
    let preferred_versions = vec![ProtocolVersion::V_2026_07_28];
    let lifecycle = ClientLifecycleMode::Discover { preferred_versions };
    agent.serve_with_lifecycle(here, lifecycle).await.unwrap()
}

fn text(content: &ContentBlock) -> &str {
    &content.as_text().expect("it is text").text
}

/// Id of the last result of this kind.
fn id(made: &Value, is: &str) -> i64 {
    let results = made["results"].as_array().unwrap();
    let found = results.iter().rev().find(|result| result["is"] == is);
    found.unwrap_or_else(|| panic!("no {is} in {made}"))["id"].as_i64().unwrap()
}

fn kinds(made: &Value) -> Vec<&str> {
    let results = made["results"].as_array().unwrap();
    results.iter().map(|result| result["is"].as_str().unwrap()).collect()
}

fn words(value: &Value) -> &str {
    value.as_str().unwrap_or_else(|| panic!("no text: {value}"))
}

fn images(result: &CallToolResult) -> usize {
    result.content.iter().filter(|content| content.as_image().is_some()).count()
}

#[tokio::test]
async fn the_tools_are_described_well() {
    let bench = Bench::new().await;
    let listed = bench.client.list_all_tools().await.unwrap();
    let names: Vec<&str> = listed.iter().map(|tool| tool.name.as_ref()).collect();
    let expected = [
        "make_game_asset",
        "wait",
        "look",
        "overview",
        "list_results",
        "make_pictures",
        "edit_picture",
        "enlarge_picture",
        "make_3d_model",
        "prepare_model",
        "add_skeleton",
        "make_material",
        "make_building_pieces",
        "export_asset",
        "cancel",
    ];
    assert_eq!(names, expected);
    assert_eq!(bench.client.list_all_tools().await.unwrap(), listed, "always the same");

    for tool in &listed {
        let about = tool.description.as_deref().unwrap_or_default();
        assert!((40..700).contains(&about.len()), "{}: {}", tool.name, about.len());
        let schema = Value::Object(tool.input_schema.as_ref().clone());
        assert_eq!(schema["type"], "object", "{}", tool.name);
        assert_eq!(schema["additionalProperties"], false, "{}", tool.name);
        let text = schema.to_string();
        for noise in ["$ref", "$defs", "null", "\"format\"", "$schema"] {
            assert!(!text.contains(noise), "{}: {noise} in {text}", tool.name);
        }
        for (name, property) in schema["properties"].as_object().unwrap() {
            let is_known = ["type", "enum"].iter().any(|key| property.get(key).is_some());
            assert!(is_known, "{}.{name}: {property}", tool.name);
        }
        let hints = tool.annotations.as_ref().unwrap();
        let reads = ["wait", "look", "overview", "list_results"].contains(&tool.name.as_ref());
        assert_eq!(hints.read_only_hint, Some(reads), "{}", tool.name);
    }
    assert!(tools::INSTRUCTIONS.len() <= 4000, "{}", tools::INSTRUCTIONS.len());
    assert!(tools::INSTRUCTIONS[..500].contains("`make_game_asset`"));
    let server = bench.client.peer_info().unwrap();
    assert_eq!(server.instructions.as_deref(), Some(tools::INSTRUCTIONS));
}

#[tokio::test]
async fn a_crate_goes_all_the_way_into_the_project() {
    let bench = Bench::new().await;
    let asked = json!({
        "description": "wooden supply crate with iron corners, the word \"AMMO\" on the front",
        "name": "ammo crate",
        "size_metres": 0.8,
        "picture_model": "qwen_image",
        "model": "pixal3d",
        "triangles": 60_000,
    });
    let result = bench.result("make_game_asset", asked.clone()).await;
    let made = result.structured_content.clone().unwrap();
    assert_eq!(made["status"], "finished", "{made}");
    assert_eq!(kinds(&made), ["picture", "cut_out", "model", "prepared_model"]);
    assert!(made.get("work").is_none() && made.get("step").is_none());
    let folder = bench.in_game("assets/ammo_crate_godot");
    assert_eq!(made["exported"]["folder"], folder.to_str().unwrap());
    for file in made["exported"]["files"].as_array().unwrap() {
        assert!(
            Path::new(words(file)).is_file() && words(file).starts_with(folder.to_str().unwrap())
        );
    }
    for result in made["results"].as_array().unwrap() {
        assert!(Path::new(words(&result["file"])).is_file(), "{result}");
        assert_eq!(result["title"], "ammo crate");
    }
    // It is drawn where there is a graphics driver.
    let seen = bench.result("look", json!({ "result": id(&made, "prepared_model") })).await;
    assert_eq!(images(&result), images(&seen));
    let ready = &made["results"][3];
    assert_eq!(ready["size_metres"][1], 0.8, "{ready}");
    assert_eq!(ready["triangles"].as_array().unwrap().len(), 3);

    // The settings are those of the pages, and the user sees who asked.
    let jobs = bench.library.ask(Ask::Results { limit: 9 }).await.unwrap();
    let Heard::Jobs(jobs) = jobs else { panic!("{jobs:?}") };
    let spec = |workflow: &str| {
        &jobs.iter().find(|seen| seen.job.spec.workflow == workflow).unwrap().job.spec
    };
    assert_eq!(spec("text_to_image_qwen").preset.as_deref(), Some("prop"));
    assert_eq!(spec("image_to_3d_pixal").params["faces"], lp_core::ParamValue::Int(60_000));
    assert!(jobs.iter().all(|seen| seen.job.spec.agent.as_deref() == Some("Claude Code")));

    let told = bench.agent.progress.lock().unwrap().clone();
    assert!(told.len() > 3 && told.is_sorted_by(|a, b| a.progress < b.progress), "{told:?}");
    assert_eq!(told[0].total, Some(5.0));

    // The same name again would replace it, so nothing is made before the agent decides.
    let mistake = bench.mistake("make_game_asset", asked).await;
    assert!(mistake.contains("ammo_crate_godot") && mistake.contains("`replace`"), "{mistake}");
}

#[tokio::test]
async fn a_character_gets_a_skeleton_and_can_be_corrected() {
    let bench = Bench::new().await;
    let asked = json!({ "description": "old knight", "kind": "character", "quality": "draft",
                        "engine": "unity", "folder": "Assets/People" });
    let made = bench.call("make_game_asset", asked).await;
    assert_eq!(kinds(&made), ["picture", "cut_out", "model", "prepared_model", "character"]);
    let folder = bench.in_game("Assets/People/old_knight_character_unity");
    assert_eq!(made["exported"]["folder"], folder.to_str().unwrap());

    let character = id(&made, "character");
    let look = json!({ "result": character, "sides": ["front", "left"], "pose": "squat" });
    let seen = bench.result("look", look).await;
    if seen.is_error == Some(true) {
        assert!(text(&seen.content[0]).contains("no graphics driver"), "{seen:?}");
    } else {
        assert_eq!(images(&seen), 2);
    }

    // Only what is given changes.
    let ready = id(&made, "prepared_model");
    let again = json!({ "model": ready, "size_metres": 2.1, "turn": 90 });
    let again = bench.call("prepare_model", again).await;
    let again = id(&again, "prepared_model");
    let jobs = bench.library.ask(Ask::Look(vec![ready, again])).await.unwrap();
    let Heard::Jobs(jobs) = jobs else { panic!("{jobs:?}") };
    let [old, new] = [0, 1].map(|index: usize| jobs[index].job.spec.params.clone());
    assert_eq!(new["size"], lp_core::ParamValue::Float(2.1));
    for (name, value) in old.iter().filter(|(name, _)| !["size", "turn"].contains(&name.as_str())) {
        assert_eq!(new.get(name), Some(value), "{name}");
    }
    let rigged = bench.call("add_skeleton", json!({ "model": again, "bend": "stiff" })).await;
    let export = json!({ "result": id(&rigged, "character"), "engine": "unity",
                         "folder": "Assets/People", "replace": true });
    let exported = bench.call("export_asset", export).await;
    assert_eq!(exported["folder"], folder.to_str().unwrap());
    let wrong = bench.mistake("prepare_model", json!({ "model": character })).await;
    assert!(wrong.contains("has a skeleton already"), "{wrong}");
}

#[tokio::test]
async fn pictures_are_made_edited_enlarged_and_copied() {
    let bench = Bench::new().await;
    let asked = json!({ "description": "a harbour at night", "kind": "concept_art", "count": 3,
                        "seed": 7, "shape": "wide" });
    let result = bench.result("make_pictures", asked).await;
    let made = result.structured_content.clone().unwrap();
    assert_eq!((kinds(&made).len(), images(&result)), (3, 1), "{made}");
    assert!(words(&made["results"][2]["settings"]).contains("1360 × 768 · seed 9"), "{made}");
    let first = id(&made, "picture");

    let from = json!({ "description": "a harbour by day", "start_from": first, "strength": 0.4 });
    bench.call("make_pictures", from).await;
    let photo = bench.in_game("photo.png");
    RgbImage::from_pixel(640, 480, Rgb([90, 120, 150])).save(&photo).unwrap();
    let edit = json!({ "pictures": [first, "photo.png"], "instruction": "add a ship" });
    let edited = bench.call("edit_picture", edit).await;
    // Models like to put ids in quotes.
    let larger = bench.call("enlarge_picture", json!({ "picture": first.to_string() })).await;
    assert!(words(&larger["results"][0]["settings"]).contains("enlarged"));
    let mistake = bench.mistake("enlarge_picture", json!({ "picture": "photo.png" })).await;
    assert!(mistake.contains("`description`"), "{mistake}");
    let words = json!({ "picture": "photo.png", "description": "a wall" });
    bench.call("enlarge_picture", words).await;

    let export = json!({ "result": id(&edited, "picture"), "name": "Harbour", "folder": "art" });
    bench.call("export_asset", export.clone()).await;
    assert!(bench.in_game("art/harbour.png").is_file());
    assert!(bench.mistake("export_asset", export).await.contains("`replace`"));
    assert_eq!(images(&bench.result("look", json!({ "result": first })).await), 1);
}

#[tokio::test]
async fn a_picture_of_the_project_becomes_a_model() {
    let bench = Bench::new().await;
    // An object without a background is used as it is.
    let file = bench.in_game("old_lantern.png");
    let image = image::RgbaImage::from_fn(640, 640, |x, y| {
        let inside = (160..480).contains(&x) && (100..540).contains(&y);
        image::Rgba([120, 80, 40, if inside { 255 } else { 0 }])
    });
    image.save(&file).unwrap();
    let asked = json!({ "picture": "old_lantern.png", "quality": "draft" });
    let made = bench.call("make_3d_model", asked).await;
    assert_eq!(kinds(&made), ["model"]);
    assert_eq!(made["results"][0]["title"], "old lantern");
    let model = id(&made, "model");
    let wrong = bench.mistake("export_asset", json!({ "result": model })).await;
    assert!(wrong.contains("`prepare_model`"), "{wrong}");

    // The picture that is already there is used, not a new one.
    let picture = bench.picture().await;
    let asked = json!({ "picture": picture, "name": "tub", "quality": "draft" });
    let made = bench.call("make_game_asset", asked).await;
    assert_eq!(kinds(&made), ["cut_out", "model", "prepared_model"]);
    assert!(bench.in_game("assets/tub_godot").is_dir());

    RgbImage::new(40, 40).save(bench.in_game("tiny.png")).unwrap();
    let mistake = bench.mistake("make_3d_model", json!({ "picture": "tiny.png" })).await;
    assert!(mistake.contains("far too small"), "{mistake}");
}

#[tokio::test]
async fn a_material_covers_building_pieces() {
    let bench = Bench::new().await;
    let asked = json!({ "description": "old red bricks", "surface": "wall", "relief": 150,
                        "folder": "materials" });
    let made = bench.call("make_material", asked).await;
    assert_eq!(kinds(&made), ["texture", "maps", "material"]);
    assert!(bench.in_game("materials/old_red_bricks_material_godot").is_dir());
    let material = id(&made, "material");
    for result in ["texture", "maps", "material"].map(|is| id(&made, is)) {
        let seen = bench.result("look", json!({ "result": result })).await;
        assert!(images(&seen) == 2 || text(&seen.content[0]).contains("no graphics driver"));
    }

    let asked = json!({ "walls": material, "grid_metres": 3.5, "pieces": ["wall", "wall", "floor"],
                        "folder": "kit", "engine": "blender" });
    let built = bench.call("make_building_pieces", asked).await;
    assert_eq!(kinds(&built), ["building_pieces"]);
    assert!(words(&built["results"][0]["settings"]).starts_with("2 pieces · grid 3.5 m"));
    assert!(bench.in_game("kit/old_red_bricks_pieces_blender").is_dir());

    let steep = json!({ "walls": material, "grid_metres": 1.0 });
    assert!(bench.mistake("make_building_pieces", steep).await.contains("too steep"));
    let sloping = bench.call(
        "make_building_pieces",
        json!({ "walls": material,
                                                             "grid_metres": 2.5 }),
    );
    assert!(words(&sloping.await["warnings"][0]).contains("degrees"));
    let wrong = json!({ "walls": id(&made, "texture") });
    assert!(bench.mistake("make_building_pieces", wrong).await.contains("`make_material`"));
}

#[tokio::test]
async fn work_goes_on_while_nobody_waits() {
    let slow = Ready { tick: Duration::from_millis(12), ..READY };
    let mut bench = Bench::with(slow).await;
    let asked = json!({ "description": "a barrel", "count": 2, "wait_seconds": 0 });
    let first = bench.call("make_pictures", asked.clone()).await;
    assert_eq!(first["status"], "working", "{first}");
    let work = words(&first["work"]).to_owned();
    assert!(words(&first["next"]).contains(&work));
    let second = bench.call("make_pictures", asked).await;
    let overview = bench.call("overview", json!({})).await;
    assert_eq!(overview["works"].as_array().unwrap().len(), 2, "{overview}");

    // The jobs of the first one come before those of the second.
    tokio::time::sleep(Duration::from_millis(400)).await;
    let later = json!({ "work": second["work"], "seconds": 0 });
    let waiting = bench.call("wait", later).await;
    assert!(waiting["jobs_waiting_before"].as_u64().is_some_and(|jobs| jobs > 0), "{waiting}");
    assert_eq!(waiting["step"], "1 of 1: Make the picture");
    let cancelled = bench.call("cancel", json!({ "work": second["work"] })).await;
    assert_eq!(cancelled["status"], "cancelled", "{cancelled}");

    let done = bench.call("wait", json!({ "work": work })).await;
    assert_eq!((words(&done["status"]), kinds(&done).len()), ("finished", 2), "{done}");
    assert_eq!(bench.call("wait", json!({ "work": work })).await, done, "it can be read again");
    let jobs = bench.library.ask(Ask::Overview).await.unwrap();
    let Heard::Overview(now) = jobs else { panic!("{jobs:?}") };
    assert!(now.active.is_empty(), "the cancelled jobs are gone: {:?}", now.active);

    // After a restart the results are still there, but not the works.
    bench.restart().await;
    let mistake = bench.mistake("wait", json!({ "work": work })).await;
    assert!(mistake.contains("`list_results`"), "{mistake}");
    let listed = bench.call("list_results", json!({ "search": "BARREL" })).await;
    assert_eq!(kinds(&listed), ["picture", "picture"]);
    assert!(listed["results"][0]["made"].is_string());
    bench.call("look", json!({ "result": id(&done, "picture") })).await;
    let none = bench.call("list_results", json!({ "search": "dragon" })).await;
    assert!(words(&none["note"]).contains("None of"));
}

#[tokio::test]
async fn there_is_a_limit_for_works() {
    let still = Ready { tick: Duration::from_secs(60), ..READY };
    let bench = Bench::with(still).await;
    let asked = json!({ "description": "a barrel", "wait_seconds": 0 });
    for _ in 0..20 {
        bench.call("make_pictures", asked.clone()).await;
    }
    let mistake = bench.mistake("make_pictures", asked).await;
    assert!(mistake.contains("20 works") && mistake.contains("`cancel`"), "{mistake}");
}

#[tokio::test]
async fn too_little_memory_is_tried_again_and_a_crash_is_told() {
    let bench = Bench::with(Ready { problems: true, ..READY }).await;
    // The third picture needs more memory than there is, the fifth one stops the engine.
    let asked = json!({ "description": "a barrel", "count": 5 });
    let made = bench.call("make_pictures", asked).await;
    let expected = "One of them was not made. The engine stopped while it was working on this \
                    image. Try again.";
    assert_eq!(made["warnings"], json!([expected]), "{made}");
    assert_eq!(kinds(&made).len(), 4);
    let jobs = bench.library.ask(Ask::Results { limit: 9 }).await.unwrap();
    let Heard::Jobs(jobs) = jobs else { panic!("{jobs:?}") };
    assert!(jobs.iter().any(|seen| seen.job.spec.low_memory), "one was made with less memory");
}

/// Every job of this workflow ends like this, up to `times`.
fn ends(workflow: &'static str, status: JobStatus, times: usize) -> Twist {
    let left = AtomicUsize::new(times);
    Arc::new(move |_, mut answer| {
        let Ok(Heard::Jobs(jobs)) = &mut answer else { return answer };
        for seen in jobs.iter_mut().filter(|seen| seen.job.spec.workflow == workflow) {
            let is_new = seen.job.status == JobStatus::Succeeded
                && left
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                    .is_ok();
            if is_new {
                seen.job.status = status;
            }
        }
        answer
    })
}

#[tokio::test]
async fn an_interrupted_job_is_tried_again_twice() {
    let bench = Bench::twisted(READY, ends("text_to_image", JobStatus::Interrupted, 2)).await;
    let made = bench.call("make_pictures", json!({ "description": "a barrel" })).await;
    assert_eq!(made["status"], "finished", "{made}");

    let bench = Bench::twisted(READY, ends("text_to_image", JobStatus::Interrupted, 3)).await;
    let failed = bench.result("make_pictures", json!({ "description": "a barrel" })).await;
    assert_eq!(failed.is_error, Some(true));
    assert_eq!(failed.structured_content.unwrap()["status"], "failed");
}

#[tokio::test]
async fn a_job_that_the_user_cancels_ends_the_work() {
    let bench = Bench::twisted(READY, ends("cut_out", JobStatus::Cancelled, 1)).await;
    let ended = bench.call("make_game_asset", json!({ "description": "a barrel" })).await;
    assert_eq!((words(&ended["status"]), kinds(&ended)), ("cancelled", vec!["picture"]));
    assert!(words(&ended["problem"]).contains("The user has cancelled"));
}

#[tokio::test]
async fn a_host_that_is_silent_for_a_moment_does_not_end_the_work() {
    let silent = AtomicUsize::new(3);
    let less = |count: usize| count.checked_sub(1);
    let twist: Twist = Arc::new(move |ask, answer| {
        let is_silent = matches!(ask, Ask::Look(_))
            && silent.try_update(Ordering::SeqCst, Ordering::SeqCst, less).is_ok();
        if is_silent { Err("localpipe does not answer.".into()) } else { answer }
    });
    let bench = Bench::twisted(READY, twist).await;
    bench.picture().await;

    // The user can also switch agents off.
    let off: Twist = Arc::new(|_, _| Err("The user has switched agents off.".into()));
    let bench = Bench::twisted(READY, off).await;
    let mistake = bench.mistake("make_pictures", json!({ "description": "a barrel" })).await;
    assert_eq!(mistake, "The user has switched agents off.");
}

#[tokio::test]
async fn a_failure_names_what_is_finished() {
    let bench = Bench::twisted(READY, ends("image_to_3d", JobStatus::Failed, 9)).await;
    let failed = bench.result("make_game_asset", json!({ "description": "a barrel" })).await;
    let told = failed.structured_content.unwrap();
    assert_eq!((words(&told["status"]), failed.is_error), ("failed", Some(true)));
    assert_eq!(kinds(&told), ["picture", "cut_out"]);
    assert_eq!(told["step"], "3 of 5: Make the 3D model");
    assert!(words(&told["next"]).contains("single steps") && told["problem"].is_string());
    assert!(!bench.in_game("assets").exists());
}

#[tokio::test]
async fn mistakes_are_explained() {
    let bench = Bench::new().await;
    let picture = bench.picture().await;
    let cases = [
        ("make_pictures", json!({}), "missing field `description`"),
        ("make_pictures", json!({ "description": " " }), "description is empty"),
        ("make_pictures", json!({ "description": "x", "size": 3 }), "unknown field `size`"),
        ("make_pictures", json!({ "description": "x", "count": 9 }), "`count` has to be between 1"),
        ("make_pictures", json!({ "description": "x", "count": "many" }), "`count`: invalid type"),
        ("make_pictures", json!({ "description": "x", "width": 512 }), "both `width` and `height`"),
        (
            "make_pictures",
            json!({ "description": "x", "kind": "poster" }),
            "`kind`: unknown variant",
        ),
        ("make_pictures", json!({ "description": "x", "model": "dalle" }), "z_image, qwen_image"),
        ("make_pictures", json!({ "description": "x", "loras": [{ "file": "no" }] }), "no LoRA no"),
        ("make_pictures", json!({ "description": "x", "how": "pose" }), "`start_from`"),
        ("make_pictures", json!({ "description": "x", "start_from": 99 }), "no result 99"),
        ("make_pictures", json!({ "description": "x", "start_from": true }), "is no picture"),
        ("edit_picture", json!({ "pictures": [], "instruction": "x" }), "1 to 3 pictures"),
        (
            "edit_picture",
            json!({ "pictures": [picture], "instruction": "x", "model": "z_image" }),
            "Only `qwen_image` and `flux`",
        ),
        ("make_game_asset", json!({}), "`description` of the object, or a `picture`"),
        ("make_game_asset", json!({ "description": "x", "size_metres": -1 }), "`size_metres`"),
        ("make_game_asset", json!({ "description": "x", "triangles": 9 }), "`triangles`"),
        ("make_game_asset", json!({ "description": "x", "levels": 9 }), "`levels`"),
        ("prepare_model", json!({ "model": picture }), "is a `picture`"),
        ("prepare_model", json!({ "model": 99 }), "no result 99"),
        ("add_skeleton", json!({ "model": picture }), "`prepared_model` is needed"),
        ("make_material", json!({ "description": "x", "surface": "ice" }), "`surface`"),
        (
            "make_material",
            json!({ "description": "x", "surface": "rock", "keep_photo": true }),
            "together with `picture`",
        ),
        ("look", json!({ "result": picture, "pose": "walk" }), "`add_skeleton`"),
        ("list_results", json!({ "limit": 0 }), "`limit`"),
        ("cancel", json!({ "work": "w1" }), "no work w1"),
    ];
    for (tool, arguments, expected) in cases {
        let mistake = bench.mistake(tool, arguments.clone()).await;
        assert!(mistake.contains(expected), "{tool} {arguments}: {mistake}");
    }
    let unknown = bench.client.call_tool(CallToolRequestParams::new("paint")).await;
    assert!(unknown.is_err(), "an unknown tool is a mistake in the protocol");
    let listed = bench.call("list_results", json!({})).await;
    assert_eq!(kinds(&listed).len(), 1, "no mistake has made anything");
}

#[tokio::test]
async fn other_folders_stay_closed() {
    let bench = Bench::new().await;
    let picture = bench.picture().await;
    let away = tempfile::tempdir().unwrap();
    let secret = away.path().join("secret.png");
    RgbImage::new(900, 900).save(&secret).unwrap();
    std::os::unix::fs::symlink(&secret, bench.in_game("link.png")).unwrap();
    std::os::unix::fs::symlink(away.path(), bench.in_game("away")).unwrap();
    let library = bench.data.path().join("library/images");
    for path in [secret.to_str().unwrap(), "link.png", "../x.png", library.to_str().unwrap()] {
        let asked = json!({ "pictures": [path], "instruction": "x" });
        bench.mistake("edit_picture", asked).await;
        bench.mistake("make_game_asset", json!({ "picture": path })).await;
    }
    for folder in [away.path().to_str().unwrap(), "away", "away/new", "..", "a/../../b"] {
        let asked = json!({ "result": picture, "folder": folder });
        bench.mistake("export_asset", asked).await;
        let asked = json!({ "description": "x", "folder": folder });
        bench.mistake("make_game_asset", asked).await;
    }
    assert_eq!(std::fs::read_dir(away.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn what_is_missing_is_said_before_anything_is_made() {
    let missing =
        &["pixal3d-int8", "z-image-turbo-int8", "qwen-image-2.1-turbo-int8", "trellis2-bf16"];
    let bench = Bench::with(Ready { missing, tools: false, ..READY }).await;
    let asked = json!({ "description": "a crate", "model": "pixal3d" });
    let mistake = bench.mistake("make_game_asset", asked).await;
    assert!(mistake.contains("Pixal3D (") && mistake.contains("Models page"), "{mistake}");
    let asked = json!({ "description": "a crate", "picture_model": "qwen_image" });
    assert!(bench.mistake("make_3d_model", asked).await.contains("Qwen-Image-2.1 Turbo"));
    let mistake = bench.mistake("make_game_asset", json!({ "description": "a crate" })).await;
    assert!(mistake.contains("Run the setup again"), "{mistake}");

    let overview = bench.call("overview", json!({})).await;
    assert_eq!(overview["ready"], false);
    assert_eq!(overview["engine_of_project"], "Godot");
    let installed = |list: &str, index: usize| overview[list][index]["installed"].clone();
    assert_eq!([0, 1, 2].map(|i| installed("picture_models", i)), [false, false, true]);
    assert_eq!([0, 1].map(|i| installed("model_makers", i)), [true, false]);
    assert!(words(&overview["missing_models"][0]).starts_with("Z-Image-Turbo: "));
    let count = overview["missing_models"].as_array().unwrap().len();
    assert_eq!(count, missing.len() - 1, "a spare model is not missed");
    assert!(!overview["loras"].as_array().unwrap().is_empty());

    // Without the usual model, one that is there makes the picture.
    let made = bench.call("make_pictures", json!({ "description": "a barrel" })).await;
    assert_eq!(made["status"], "finished");
}
