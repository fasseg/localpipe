//! The list of tools, and which part of the program answers each of them.

use std::sync::Arc;

use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use rmcp::schemars::{JsonSchema, generate::SchemaSettings};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::answer::Answer;
use super::shop::{Shop, Told};
use super::work::Caller;
use super::{look, materials, objects, params, pictures, status};

/// Claude Code cuts it at 4096 characters. The first lines have to be enough to begin.
pub const INSTRUCTIONS: &str = "\
localpipe makes game assets on the graphics card of this computer: pictures, 3D models, characters \
with a skeleton, materials and building pieces.

For a finished 3D asset in the project, call `make_game_asset` once, with a `description` of one \
object, its `kind` and its `size_metres`. It makes the picture, the 3D model, levels of detail, \
collision shapes and a skeleton for characters, then writes the files for the game engine.

Good to know:
- Tools that make something wait up to 100 seconds. If the answer says `working`, call `wait` with \
the id of the `work`, again and again until it is finished. A 3D model in standard quality takes 1 \
to 5 minutes. Do something else in between if you can; the work goes on.
- Every result has an `id`, a number, that all other tools take. Ids stay valid; ids of works are \
forgotten when this server is started again. `list_results` finds earlier results.
- Judge what you have made: finished work comes with a small preview, and `look` shows a result \
from any side.
- Descriptions are for image models: English, one or two sentences, what is there and what it is \
made of. For 3D: exactly one object, no scene, no background.
- Characters: nothing in the hands and no wide robe, because it sticks to the arms and legs when \
they move. Make weapons, tools and bags as props of their own. They are exported with `movements` \
such as `walk`, which play in the game engine; `overview` lists all of them.
- Writing on an object: put the words in quotes and use `model`: `pixal3d`. Only for more than a \
few words use `picture_model`: `qwen_image`, too. The sides that the picture does not show are \
guessed, so writing there is not readable.
- To save time, begin with `quality`: `draft`, or with `make_pictures` and `count`: 4, then give \
the best one as `picture`.
- To correct a 3D model that leans, looks the wrong way or has the wrong size, use `prepare_model` \
with the changes, then `export_asset`. That takes seconds. Only a wrong shape needs a new model.
- There is one graphics card, and jobs wait for each other. Many calls at once do not make it \
faster.
- Files can only be read from and written to the folders in `overview`. Relative paths begin in \
the project.
- If a model is missing, only the user can download it. Say which one, and use another if the \
answer offers it.";

/// Follows the instructions for agents on other computers.
pub const FROM_ELSEWHERE: &str = "
- You work on another computer than localpipe. All paths are on the computer of localpipe, and \
files are written there. You can only use them if both computers share that folder. If you do not \
find an exported file, tell the user where it is and let them copy it.";

struct Entry {
    name: &'static str,
    title: &'static str,
    about: &'static str,
    schema: fn() -> JsonObject,
    does: Does,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Does {
    Read,
    /// Adds results to the library.
    Make,
    /// Writes into the project, and replaces files if that is asked for.
    Write,
    Stop,
}

/// Their order never changes, so that clients can keep them in their cache.
const TOOLS: [Entry; 15] = [
    Entry {
        name: "make_game_asset",
        title: "Make a game asset",
        about: "Makes one finished 3D asset and puts its files into the project: picture, 3D \
                model, levels of detail, collision shapes, a skeleton for characters, export for \
                the game engine. Use it for every prop, character or building piece, unless you \
                need a single step. Give a `description` or a `picture`. Returns the exported \
                files, the results of all steps and a preview. Takes 1 to 6 minutes, with \
                `quality`: `draft` about 1 minute: if the answer says `working`, call `wait`.",
        schema: schema::<params::MakeGameAsset>,
        does: Does::Write,
    },
    Entry {
        name: "wait",
        title: "Wait for a work",
        about: "Waits until a work is finished, at most `seconds`, and returns the same as the \
                tool that started it: results if it is finished, otherwise how far it is. Call it \
                again as long as it says `working`.",
        schema: schema::<params::Wait>,
        does: Does::Read,
    },
    Entry {
        name: "look",
        title: "Look at a result",
        about: "Shows a result as pictures, so that you can judge it: a picture itself, or \
                drawings of a 3D model from the `sides` you choose, a character also in a `pose`, \
                a material on a ball. Returns size and triangles, too. Takes a few seconds.",
        schema: schema::<params::Look>,
        does: Does::Read,
    },
    Entry {
        name: "overview",
        title: "What localpipe can do here",
        about: "Says what is installed and missing, which models are good for what, which LoRAs \
                there are, which folders can be used, what is being made and how long things \
                take. Use it before choosing a model or a LoRA, or if something is missing.",
        schema: schema::<params::Overview>,
        does: Does::Read,
    },
    Entry {
        name: "list_results",
        title: "List results",
        about: "Lists finished results, newest first: id, what it is, title, settings, file and \
                date. Use it to find earlier work, also of the user.",
        schema: schema::<params::ListResults>,
        does: Does::Read,
    },
    Entry {
        name: "make_pictures",
        title: "Make pictures",
        about: "Makes 1 to 8 pictures from a description: concept art, sprites, photos, \
                references for 3D models. Can start from another picture, or take only its pose, \
                depth or outline. Returns ids, files and a preview. About 15 seconds for each.",
        schema: schema::<params::MakePictures>,
        does: Does::Make,
    },
    Entry {
        name: "edit_picture",
        title: "Edit a picture with words",
        about: "Changes a picture as the instruction says and keeps the rest, or combines up to 3 \
                pictures. The original stays. Returns ids, files and a preview. 30 seconds to 2 \
                minutes for each.",
        schema: schema::<params::EditPicture>,
        does: Does::Make,
    },
    Entry {
        name: "enlarge_picture",
        title: "Enlarge a picture",
        about: "Makes a picture twice as wide and high, up to 4 megapixels, with new fine detail. \
                Not needed before making a 3D model. Takes about 45 seconds.",
        schema: schema::<params::EnlargePicture>,
        does: Does::Make,
    },
    Entry {
        name: "make_3d_model",
        title: "Make a 3D model",
        about: "Makes only the raw 3D model from a description or a picture. Use it to compare \
                versions; for a finished asset use `make_game_asset`. It needs `prepare_model` \
                before an engine can use it. 30 seconds to 25 minutes, depending on `quality`.",
        schema: schema::<params::Make3dModel>,
        does: Does::Make,
    },
    Entry {
        name: "prepare_model",
        title: "Make a 3D model ready for games",
        about: "Gives a 3D model its real size, direction, pivot, triangle limit, levels of \
                detail and collision shapes. Also the way to correct a finished asset: give the \
                id of its `prepared_model` and only what should change. Then use `export_asset`. \
                Takes about 5 seconds.",
        schema: schema::<params::PrepareModel>,
        does: Does::Make,
    },
    Entry {
        name: "add_skeleton",
        title: "Add a skeleton",
        about: "Gives a prepared model of someone on two legs a humanoid skeleton that common \
                animations fit. `make_game_asset` does this for characters by itself. Takes about \
                2 seconds.",
        schema: schema::<params::AddSkeleton>,
        does: Does::Make,
    },
    Entry {
        name: "make_material",
        title: "Make a material",
        about: "Makes a seamless material from a description or a photo: colour, relief, height, \
                roughness, occlusion and metal. With `folder` it is exported for the engine, too. \
                Use it for floors, walls and terrain. Takes about 1 minute, with 2k about 4.",
        schema: schema::<params::MakeMaterial>,
        does: Does::Write,
    },
    Entry {
        name: "make_building_pieces",
        title: "Make building pieces",
        about: "Makes walls, doorways, windows, floors, stairs and ramps that fit together on a \
                grid and are covered with finished materials. Call `make_material` first. With \
                `folder` they are exported, too. Takes a few seconds.",
        schema: schema::<params::MakeBuildingPieces>,
        does: Does::Write,
    },
    Entry {
        name: "export_asset",
        title: "Export into the project",
        about: "Writes a finished result into the project, in the form that the game engine \
                expects. Pictures are copied as PNG. Returns the files. Takes a second.",
        schema: schema::<params::ExportAsset>,
        does: Does::Write,
    },
    Entry {
        name: "cancel",
        title: "Cancel a work",
        about: "Stops a work and takes its jobs out of the queue. Results that are finished stay.",
        schema: schema::<params::Cancel>,
        does: Does::Stop,
    },
];

pub fn all() -> Vec<Tool> {
    TOOLS.iter().map(tool).collect()
}

fn tool(entry: &Entry) -> Tool {
    let hints = ToolAnnotations::with_title(entry.title)
        .read_only(entry.does == Does::Read)
        .destructive(matches!(entry.does, Does::Write | Does::Stop))
        .idempotent(matches!(entry.does, Does::Read | Does::Stop))
        .open_world(false);
    Tool::new(entry.name, entry.about, Arc::new((entry.schema)())).with_annotations(hints)
}

fn schema<T: JsonSchema>() -> JsonObject {
    let settings = SchemaSettings::draft2020_12().with(|s| s.inline_subschemas = true);
    let schema = settings.into_generator().into_root_schema_for::<T>();
    let mut schema = serde_json::to_value(schema).expect("a schema is plain JSON");
    tidy(&mut schema);
    let Value::Object(mut schema) = schema else { unreachable!("parameters are structs") };
    schema.entry("properties").or_insert_with(|| Value::Object(JsonObject::new()));
    schema
}

/// Leaves out what costs an agent tokens and tells it nothing.
fn tidy(value: &mut Value) {
    match value {
        Value::Object(map) => {
            // Optional is what is not required. Nobody has to send null.
            if let Some(Value::Array(types)) = map.get_mut("type") {
                types.retain(|kind| kind != "null");
                if let [kind] = types.as_slice() {
                    let kind = kind.clone();
                    map.insert("type".into(), kind);
                }
            }
            if let Some(Value::Array(choices)) = map.get_mut("anyOf") {
                choices.retain(|choice| choice.get("type") != Some(&"null".into()));
                if let [Value::Object(only)] = choices.as_slice() {
                    let only = only.clone();
                    map.remove("anyOf");
                    only.into_iter().for_each(|(key, value)| {
                        map.entry(key).or_insert(value);
                    });
                }
            }
            if let Some(Value::Array(words)) = map.get_mut("enum") {
                words.retain(|word| !word.is_null());
            }
            for name in ["$schema", "title", "format"] {
                // A property can have such a name, but then its value is a schema.
                if map.get(name).is_some_and(Value::is_string) {
                    map.remove(name);
                }
            }
            if let Some(Value::String(about)) = map.get_mut("description") {
                // Lines end where the comment in the code does.
                *about = about.replace('\n', " ");
            }
            if map.get("default").is_some_and(Value::is_null) {
                map.remove("default");
            }
            map.values_mut().for_each(tidy);
        }
        Value::Array(values) => values.iter_mut().for_each(tidy),
        _ => {}
    }
}

/// `None` if there is no such tool.
pub async fn call(
    shop: &Arc<Shop>,
    name: &str,
    given: JsonObject,
    caller: &Caller,
) -> Option<Told<Answer>> {
    macro_rules! with {
        ($params:ident => $answer:expr) => {
            match read(given) {
                Ok($params) => $answer.await,
                Err(mistake) => Err(mistake),
            }
        };
    }
    Some(match name {
        "make_game_asset" => with!(params => objects::game_asset(shop, params, caller)),
        "wait" => with!(params => wait(shop, params, caller)),
        "look" => with!(params => look::show(shop, params)),
        "overview" => with!(params => overview(shop, params)),
        "list_results" => with!(params => status::results(shop, params)),
        "make_pictures" => with!(params => pictures::make(shop, params, caller)),
        "edit_picture" => with!(params => pictures::edit(shop, params, caller)),
        "enlarge_picture" => with!(params => pictures::enlarge(shop, params, caller)),
        "make_3d_model" => with!(params => objects::model(shop, params, caller)),
        "prepare_model" => with!(params => objects::prepare(shop, params, caller)),
        "add_skeleton" => with!(params => objects::add_skeleton(shop, params, caller)),
        "make_material" => with!(params => materials::material(shop, params, caller)),
        "make_building_pieces" => with!(params => materials::pieces(shop, params, caller)),
        "export_asset" => with!(params => objects::export(shop, params)),
        "cancel" => with!(params => cancel(shop, params, caller)),
        _ => return None,
    })
}

/// Mistakes come back as sentences that name the parameter.
fn read<T: DeserializeOwned>(given: JsonObject) -> Told<T> {
    let parse = |given: &JsonObject| serde_json::from_value::<T>(Value::Object(given.clone()));
    let error = match parse(&given) {
        Ok(params) => return Ok(params),
        Err(error) => error.to_string(),
    };
    // serde does not say where it was. Without the wrong value, it complains about something else.
    let is_wrong = |name: &&String| {
        let mut rest = given.clone();
        rest.remove(*name);
        let other = parse(&rest).err().map(|error| error.to_string());
        other != Some(error.clone()) && !error.contains("field")
    };
    let place = given.keys().find(is_wrong).map(|name| format!("`{name}`: "));
    Err(format!("{}{error}. Nothing was made.", place.unwrap_or_default()))
}

async fn overview(shop: &Arc<Shop>, _: params::Overview) -> Told<Answer> {
    status::overview(shop).await
}

async fn wait(shop: &Arc<Shop>, params: params::Wait, caller: &Caller) -> Told<Answer> {
    let work = shop.works.get(&params.work)?;
    pictures::answer(shop, &work, params.seconds, caller).await
}

async fn cancel(shop: &Arc<Shop>, params: params::Cancel, caller: &Caller) -> Told<Answer> {
    /// Long enough for the jobs to be taken out of the queue.
    const MOMENT: u64 = 5;
    let work = shop.works.get(&params.work)?;
    work.stop();
    pictures::answer(shop, &work, Some(MOMENT), caller).await
}
