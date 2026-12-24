//! Fills a workflow template with a job's values.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path};

use lp_core::{AddonKind, JobError, JobSpec, LoraUse, ParamValue};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::errors::{error, invalid, other};

/// Name of the parameter that chooses a file below `models/checkpoints`.
const CHECKPOINT: &str = "checkpoint";

type NodeId = String;

#[derive(Debug, Clone, Deserialize)]
pub struct Template {
    /// Catalogue ids of the models this workflow needs.
    #[serde(default)]
    pub models: Vec<String>,
    /// Parameter name to node and input.
    params: BTreeMap<String, (NodeId, String)>,
    /// Output name to node.
    pub outputs: BTreeMap<String, NodeId>,
    lora_slot: Option<LoraSlot>,
    graph: Map<String, Value>,
}

/// The two links that LoRAs are inserted behind.
#[derive(Debug, Clone, Deserialize)]
struct LoraSlot {
    model: Value,
    clip: Value,
}

/// A graph that is ready to be sent to the engine.
#[derive(Debug)]
pub struct Workflow {
    pub graph: Map<String, Value>,
    pub outputs: BTreeMap<String, NodeId>,
}

impl Template {
    pub fn load(folder: &Path, name: &str) -> Result<Self, JobError> {
        if !is_plain_path(Path::new(name)) {
            return Err(invalid(format!("There is no workflow called \"{name}\".")));
        }
        let path = folder.join(format!("{name}.json"));
        let text = std::fs::read(&path).map_err(|e| {
            other(
                format!("The workflow \"{name}\" could not be read."),
                format_args!("{path:?}: {e}"),
            )
        })?;
        serde_json::from_slice(&text).map_err(|e| JobError {
            detail: Some(e.to_string()),
            ..invalid(format!("The workflow \"{name}\" is damaged."))
        })
    }

    /// The checkpoint file that a job uses, if the workflow has that choice.
    pub fn checkpoint<'a>(&'a self, spec: &'a JobSpec) -> Option<&'a str> {
        let (node, input) = self.params.get(CHECKPOINT)?;
        match spec.params.get(CHECKPOINT) {
            Some(ParamValue::Text(file)) => Some(file),
            _ => self.graph.get(node)?["inputs"][input].as_str(),
        }
    }

    pub fn fill(mut self, spec: &JobSpec) -> Result<Workflow, JobError> {
        for (name, value) in &spec.params {
            self.set_param(name, value)?;
        }
        for (index, lora) in spec.loras.iter().enumerate() {
            self.add_lora(index, lora)?;
        }
        if spec.low_memory {
            self.decode_in_tiles();
        }
        Ok(Workflow { graph: self.graph, outputs: self.outputs })
    }

    fn set_param(&mut self, name: &str, value: &ParamValue) -> Result<(), JobError> {
        let unknown = || invalid(format!("This workflow has no setting called \"{name}\"."));
        let (node, input) = self.params.get(name).ok_or_else(unknown)?;
        let slot = self
            .graph
            .get_mut(node)
            .and_then(|n| n.get_mut("inputs")?.get_mut(input))
            .ok_or_else(|| invalid(format!("The workflow has no place for \"{name}\".")))?;
        // The value in the template says which type the engine expects.
        let filled = match (&*slot, value) {
            (Value::Bool(_), ParamValue::Bool(v)) => json!(v),
            (Value::Number(n), ParamValue::Int(v)) if n.is_f64() => json!(*v as f64),
            (Value::Number(_), ParamValue::Int(v)) => json!(v),
            (Value::Number(n), ParamValue::Float(v)) if n.is_f64() && v.is_finite() => json!(v),
            (Value::String(_), ParamValue::Text(v)) => json!(v),
            _ => return Err(invalid(format!("The value for \"{name}\" has the wrong type."))),
        };
        *slot = filled;
        Ok(())
    }

    fn decode_in_tiles(&mut self) {
        for node in self.graph.values_mut().filter(|n| n["class_type"] == "VAEDecode") {
            node["class_type"] = json!("VAEDecodeTiled");
            for (input, value) in [
                ("tile_size", 512),
                ("overlap", 64),
                ("temporal_size", 64),
                ("temporal_overlap", 8),
            ] {
                node["inputs"][input] = json!(value);
            }
        }
    }

    /// Chains a loader behind the LoRA slot and points everything that used the slot at it.
    fn add_lora(&mut self, index: usize, lora: &LoraUse) -> Result<(), JobError> {
        let Some(slot) = &mut self.lora_slot else {
            return Err(invalid("This workflow does not support LoRAs."));
        };
        let id = format!("lora_{index}");
        let (model, clip) = (json!([id, 0]), json!([id, 1]));
        for node in self.graph.values_mut() {
            let inputs = node.get_mut("inputs").and_then(Value::as_object_mut);
            for link in inputs.into_iter().flat_map(|i| i.values_mut()) {
                if *link == slot.model {
                    *link = model.clone();
                } else if *link == slot.clip {
                    *link = clip.clone();
                }
            }
        }
        // Going through text avoids 0.8 turning into 0.800000011920929.
        let strength: f64 = lora.strength.to_string().parse().unwrap_or(1.0);
        self.graph.insert(
            id,
            json!({
                "class_type": "LoraLoader",
                "inputs": {
                    "model": std::mem::replace(&mut slot.model, model),
                    "clip": std::mem::replace(&mut slot.clip, clip),
                    "lora_name": lora.file,
                    "strength_model": strength,
                    "strength_clip": strength,
                },
                "_meta": {"title": "Load LoRA"},
            }),
        );
        Ok(())
    }
}

impl Workflow {
    /// Node ids and the stage names shown to the user.
    pub fn titles(&self) -> HashMap<NodeId, String> {
        let title = |node: &Value| {
            node["_meta"]["title"].as_str().or(node["class_type"].as_str()).unwrap_or("").to_owned()
        };
        self.graph.iter().map(|(id, node)| (id.clone(), title(node))).collect()
    }

    /// Makes the output nodes save below `folder` inside the engine's output folder.
    pub fn save_into(&mut self, folder: &str) {
        for (name, node) in &self.outputs {
            if let Some(prefix) =
                self.graph.get_mut(node).and_then(|n| n["inputs"].get_mut("filename_prefix"))
            {
                *prefix = json!(format!("{folder}/{name}"));
            }
        }
    }

    /// The file inputs of image loading nodes.
    pub fn input_images(&mut self) -> impl Iterator<Item = (&NodeId, &mut Value)> {
        self.graph
            .iter_mut()
            .filter(|(_, node)| node["class_type"] == "LoadImage")
            .filter_map(|(id, node)| Some((id, node["inputs"].get_mut("image")?)))
    }
}

/// Finds a LoRA below `models/loras`.
pub fn check_lora(models: &Path, lora: &LoraUse) -> Result<(), JobError> {
    if is_addon(models, AddonKind::Lora, &lora.file) {
        return Ok(());
    }
    let message = format!("The LoRA \"{}\" is missing. Remove it or download it again.", lora.file);
    Err(error(lp_core::ErrorKind::ModelMissing, message, None))
}

/// Finds a checkpoint below `models/checkpoints`.
pub fn check_checkpoint(models: &Path, file: &str) -> Result<(), JobError> {
    if is_addon(models, AddonKind::Checkpoint, file) {
        return Ok(());
    }
    let message =
        format!("The checkpoint \"{file}\" is missing. Choose another one or download it again.");
    Err(error(lp_core::ErrorKind::ModelMissing, message, None))
}

fn is_addon(models: &Path, kind: AddonKind, file: &str) -> bool {
    is_plain_path(Path::new(file)) && models.join(kind.folder()).join(file).is_file()
}

/// True for a relative path that cannot leave its folder.
pub fn is_plain_path(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lp_core::ErrorKind;

    fn shipped(name: &str) -> Template {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../workflows");
        Template::load(&folder, name).unwrap()
    }

    fn spec(params: &[(&str, ParamValue)]) -> JobSpec {
        JobSpec {
            workflow: "text_to_image".into(),
            title: String::new(),
            params: params.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect(),
            loras: vec![],
            low_memory: false,
            written_prompt: None,
            preset: None,
            agent: None,
            training: None,
        }
    }

    fn lora(file: &str, strength: f32) -> LoraUse {
        LoraUse { file: file.into(), strength }
    }

    #[test]
    fn parameters_replace_the_template_values() {
        let spec = spec(&[
            ("prompt", ParamValue::Text("a lake".into())),
            ("width", ParamValue::Int(768)),
            ("seed", ParamValue::Int(i64::MAX)),
        ]);
        let graph = shipped("text_to_image").fill(&spec).unwrap().graph;
        assert_eq!(graph["text"]["inputs"]["text"], "a lake");
        assert_eq!(graph["latent"]["inputs"]["width"], 768);
        assert_eq!(graph["sample"]["inputs"]["seed"], i64::MAX);
        assert_eq!(graph["latent"]["inputs"]["height"], 1024, "others keep their default");
    }

    #[test]
    fn numbers_follow_the_type_in_the_template() {
        let mut template = shipped("text_to_image");
        template.params.insert("cfg".into(), ("sample".into(), "cfg".into()));
        let graph = template.clone().fill(&spec(&[("cfg", ParamValue::Int(2))])).unwrap().graph;
        assert!(graph["sample"]["inputs"]["cfg"].is_f64());
        for (name, value) in [
            ("cfg", ParamValue::Float(f64::NAN)),
            ("cfg", ParamValue::Text("2".into())),
            ("width", ParamValue::Float(768.5)),
            ("prompt", ParamValue::Int(5)),
        ] {
            let error = template.clone().fill(&spec(&[(name, value)])).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidWorkflow);
            assert!(error.message.contains(name));
        }
    }

    #[test]
    fn unknown_parameters_and_templates_are_rejected() {
        let error =
            shipped("text_to_image").fill(&spec(&[("nope", ParamValue::Int(1))])).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidWorkflow);
        assert!(error.message.contains("nope"));
        assert!(Template::load(Path::new("/tmp"), "../etc/passwd").is_err());
    }

    #[test]
    fn several_loras_are_chained_in_order() {
        let mut spec = spec(&[]);
        spec.loras = vec![lora("a.safetensors", 0.8), lora("sub/b.safetensors", -1.0)];
        let graph = shipped("text_to_image").fill(&spec).unwrap().graph;
        assert_eq!(graph["lora_0"]["inputs"]["model"], json!(["unet", 0]));
        assert_eq!(graph["lora_0"]["inputs"]["clip"], json!(["clip", 0]));
        assert_eq!(graph["lora_0"]["inputs"]["strength_model"], json!(0.8));
        assert_eq!(graph["lora_1"]["inputs"]["model"], json!(["lora_0", 0]));
        assert_eq!(graph["lora_1"]["inputs"]["clip"], json!(["lora_0", 1]));
        assert_eq!(graph["shift"]["inputs"]["model"], json!(["lora_1", 0]));
        assert_eq!(graph["text"]["inputs"]["clip"], json!(["lora_1", 1]));
    }

    #[test]
    fn a_workflow_without_a_slot_rejects_loras() {
        let mut spec = spec(&[]);
        spec.loras = vec![lora("a.safetensors", 1.0)];
        let error = shipped("image_to_3d").fill(&spec).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidWorkflow);
    }

    #[test]
    fn low_memory_decodes_in_tiles() {
        let mut spec = spec(&[]);
        let normal = shipped("text_to_image").fill(&spec).unwrap().graph;
        assert_eq!(normal["decode"]["class_type"], "VAEDecode");
        spec.low_memory = true;
        let decode = &shipped("text_to_image").fill(&spec).unwrap().graph["decode"];
        assert_eq!(decode["class_type"], "VAEDecodeTiled");
        assert_eq!(decode["inputs"]["tile_size"], 512);
        assert_eq!(decode["inputs"]["samples"], json!(["sample", 0]));
    }

    #[test]
    fn outputs_and_images_can_be_redirected() {
        let mut workflow = shipped("image_to_3d").fill(&spec(&[])).unwrap();
        workflow.save_into("job-7");
        assert_eq!(workflow.graph["save"]["inputs"]["filename_prefix"], "job-7/model");
        assert_eq!(workflow.input_images().count(), 1);
        assert_eq!(workflow.titles()["shape_sample"], "Detailed shape");
    }

    #[test]
    fn the_checkpoint_comes_from_the_job_or_the_template() {
        let template = shipped("text_to_image_sdxl");
        let own = spec(&[("checkpoint", ParamValue::Text("own.safetensors".into()))]);
        assert_eq!(template.checkpoint(&own), Some("own.safetensors"));
        assert!(template.checkpoint(&spec(&[])).unwrap().starts_with("sd_xl_base"));
        assert_eq!(shipped("text_to_image").checkpoint(&own), None);
    }

    #[test]
    fn a_lora_must_exist_inside_the_lora_folder() {
        let models = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(models.path().join("loras/sub")).unwrap();
        std::fs::write(models.path().join("loras/sub/a.safetensors"), "").unwrap();
        std::fs::write(models.path().join("x.safetensors"), "").unwrap();
        assert!(check_lora(models.path(), &lora("sub/a.safetensors", 1.0)).is_ok());
        for file in ["../x.safetensors", "b.safetensors", ""] {
            let error = check_lora(models.path(), &lora(file, 1.0)).unwrap_err();
            assert_eq!(error.kind, ErrorKind::ModelMissing);
        }
    }
}
