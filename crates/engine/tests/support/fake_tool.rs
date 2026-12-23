//! Speaks the protocol of the Python tools without Blender. Started like them, as
//! `fake-tool -I .../<tool>.py <request.json>`. The name in the request decides what happens; for
//! the export tools it starts with "export_". The files that it makes hold the request.
//! "slow" runs until it is ended, "silent" does the same without a word, "fail" reports an error,
//! "crash" ends without an answer, "empty" makes no file, "escape" names a file outside its folder,
//! "rubbish" writes other things to its output, "partial" leaves out its last file, and everything
//! else succeeds.
//! The first step is called `<process id> <process id of a child>`.

use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(args[1], "-I");
    let tool = Path::new(&args[2]).file_stem().unwrap().to_str().unwrap();
    let request: Value = serde_json::from_slice(&std::fs::read(&args[3]).unwrap()).unwrap();
    let text = |key: &str| request[key].as_str().unwrap();
    let output = Path::new(text("output"));
    assert_eq!(std::fs::read_dir(output).unwrap().count(), 0, "the output folder is empty");
    let name = text("name");
    let is_export = tool.starts_with("export");
    let action = if is_export { name.strip_prefix("export_") } else { Some(name) };

    let step = |stage: &str, step: u32| say(&json!({"stage": stage, "step": step, "steps": 3}));
    match action.unwrap_or_default() {
        "slow" => {
            let child = Command::new("sleep").arg("60").spawn().unwrap();
            step(&format!("{} {}", std::process::id(), child.id()), 1);
            std::thread::sleep(Duration::from_secs(60));
        }
        "silent" => std::thread::sleep(Duration::from_secs(60)),
        "fail" => {
            say(&json!({"error": "This model has no surface.", "detail": "ValueError: empty"}));
            std::process::exit(1);
        }
        "crash" => {
            step("Load", 1);
            eprintln!("about to crash");
            std::process::abort();
        }
        "empty" => return say(&json!({"files": []})),
        "escape" => return say(&json!({"files": ["../request.json"]})),
        "rubbish" => {
            println!("Blender 5.3.1");
            println!("[1, 2]\n{{\"info\": \"x\"}}\n\n{{broken");
            std::io::stdout().write_all(b"\xff\xfe\n").unwrap();
        }
        _ => {}
    }

    // Materials have no model.
    let model = request["model"].as_str().map(|path| std::fs::read_to_string(path).unwrap());
    step("Load", 1);
    step("Simplify", 2);
    step("Save", 3);
    // The nineteenth field of this file is the priority.
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let nice = stat.rsplit(')').next().unwrap().split_whitespace().nth(16).unwrap();
    let content = json!({"from": model, "nice": nice, "request": request}).to_string();
    let mut files: Vec<String> = match tool {
        "prepare" | "rig" => vec!["model.glb".into()],
        "finish_material" => {
            ["base_color", "normal", "orm", "height"].map(|map| format!("{map}.png")).into()
        }
        "make_pieces" => vec!["sample.glb".into(), "pieces.glb".into()],
        _ => vec![format!("{name}.glb"), "textures/colour.png".into()],
    };
    if action == Some("partial") {
        files.pop();
    }
    for file in &files {
        let path = output.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let content = match (is_export, model.as_ref()) {
            (true, Some(model)) => format!("{}: {model} {content}", text("profile")),
            (true, None) => format!("{}: {content}", text("profile")),
            (false, _) => content.clone(),
        };
        std::fs::write(path, content).unwrap();
    }
    say(&json!({"files": files}));
}

fn say(line: &Value) {
    println!("{line}");
}
