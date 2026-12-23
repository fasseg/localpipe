//! Reads the header of a `.safetensors` file and recognises the model family from it.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use lp_core::Family;
use serde_json::{Map, Value};

/// Real headers stay below 1 MB. The length comes from the file, so it is not trusted.
const MAX_HEADER: u64 = 16 << 20;

#[derive(Debug)]
pub struct Header {
    metadata: Map<String, Value>,
    /// Name and shape.
    tensors: BTreeMap<String, Vec<u64>>,
}

impl Header {
    /// Fails if this is not a complete safetensors file.
    pub fn read(path: &Path) -> io::Result<Self> {
        let invalid = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text.to_owned());
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut length = [0; 8];
        file.read_exact(&mut length)?;
        let length = u64::from_le_bytes(length);
        if length > MAX_HEADER || length > size.saturating_sub(8) {
            return Err(invalid("the header is too long"));
        }
        let mut text = vec![0; length as usize];
        file.read_exact(&mut text)?;
        let mut entries: Map<String, Value> = serde_json::from_slice(&text)?;
        let metadata = match entries.remove("__metadata__") {
            Some(Value::Object(metadata)) => metadata,
            _ => Map::new(),
        };
        let mut data = 0;
        let mut tensors = BTreeMap::new();
        for (name, entry) in entries {
            let shape = entry["shape"].as_array().map(|s| s.iter().filter_map(Value::as_u64));
            let (Some(shape), Some(end)) = (shape, entry["data_offsets"][1].as_u64()) else {
                return Err(invalid("an entry of the header is damaged"));
            };
            data = data.max(end);
            tensors.insert(name, shape.collect());
        }
        if tensors.is_empty() || data != size - 8 - length {
            return Err(invalid("the file is incomplete"));
        }
        Ok(Self { metadata, tensors })
    }

    pub fn names(&self) -> impl ExactSizeIterator<Item = &String> {
        self.tensors.keys()
    }

    /// What the file says about itself comes first, then what its tensors look like.
    pub fn family(&self) -> Option<Family> {
        let text = |key: &str| self.metadata.get(key).and_then(Value::as_str).map(str::trim);
        let named: Vec<&str> = ["modelspec.architecture", "ss_base_model_version"]
            .into_iter()
            .filter_map(text)
            .filter(|name| !name.is_empty())
            .collect();
        let family = named.iter().find_map(|name| named_family(name)).or_else(|| {
            let unknown = named.first().filter(|name| !name.to_lowercase().contains("qwen"));
            let unknown = unknown.map(|name| Family::Other(name.chars().take(40).collect()));
            self.family_of_tensors().or(unknown)
        });
        if family == Some(Family::Sdxl) {
            // Variants of SDXL look the same. The model used for training tells them apart.
            let trained_on = text("ss_sd_model_name").and_then(named_family);
            return trained_on.filter(Family::is_sdxl).or(family);
        }
        family
    }

    /// See `model_detection.py` and `lora.py` in the engine for the names.
    fn family_of_tensors(&self) -> Option<Family> {
        let other = |name: &str| Some(Family::Other(name.into()));
        self.tensors.iter().find_map(|(name, shape)| {
            let name = name.to_lowercase().replace(['.', '-'], "_");
            let has = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
            let unet = has(&["input_blocks", "output_blocks", "middle_block"])
                || has(&["down_blocks", "up_blocks", "mid_block"]);
            if unet && has(&["attn2"]) && has(&["to_k"]) && !has(&["_up_weight", "lora_b"]) {
                // The width of the text encoder.
                return match shape.last() {
                    Some(2048) => Some(Family::Sdxl),
                    Some(1024) => other("SD 2.1"),
                    Some(768) => other("SD 1.5"),
                    _ => None,
                };
            }
            if has(&["lora_te2_text_model", "conditioner_embedders_1_"]) {
                return Some(Family::Sdxl);
            }
            if shape.contains(&3840)
                && has(&["_attention_", "feed_forward", "cap_embedder", "_refiner_"])
            {
                return Some(Family::ZImage);
            }
            if has(&["img_mlp_gate_layer", "img_mlp_gate_up", "img_mlp_proj", "img_mlp_out"]) {
                return Some(Family::QwenImage2);
            }
            if has(&["img_mlp_net", "txt_mlp_net"]) {
                return other("Qwen");
            }
            let parts =
                ["_q_proj", "_k_proj", "_v_proj", "_qkv", "_mlp_in", "_mlp_out", "_attn_out"];
            if has(&["content_mode_blocks", "txt_mode_blocks"])
                || (has(&["single_blocks"]) && has(&parts))
            {
                return Some(Family::Flux3Klein);
            }
            if has(&["double_blocks", "single_blocks", "single_transformer_blocks"]) {
                return other("Flux");
            }
            None
        })
    }
}

/// Understands the spellings of the common training tools.
fn named_family(name: &str) -> Option<Family> {
    let name: String =
        name.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
    let other = |name: &str| Some(Family::Other(name.into()));
    match () {
        () if has(&["zimage"]) => Some(Family::ZImage),
        () if has(&["qwenimage2"]) => Some(Family::QwenImage2),
        () if has(&["illustrious", "noobai"]) => Some(Family::Illustrious),
        () if has(&["pony"]) => Some(Family::Pony),
        () if has(&["sdxl", "stablediffusionxl"]) => Some(Family::Sdxl),
        () if has(&["stablediffusionv1", "sdv1", "sd15"]) => other("SD 1.5"),
        () if has(&["stablediffusionv2", "sdv2"]) => other("SD 2.1"),
        () if has(&["flux3"]) => has(&["klein"]).then_some(Family::Flux3Klein),
        () if has(&["flux"]) => other("Flux"),
        () => None,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    /// A small but valid file with these tensors.
    pub fn file(metadata: &Value, tensors: &[(&str, &[u64])]) -> Vec<u8> {
        let mut header = Map::from_iter([("__metadata__".to_owned(), metadata.clone())]);
        for (index, (name, shape)) in tensors.iter().enumerate() {
            let entry = json!({"dtype": "U8", "shape": shape, "data_offsets": [index, index + 1]});
            header.insert((*name).to_owned(), entry);
        }
        let header = Value::Object(header).to_string();
        let data = vec![0; tensors.len()];
        [&(header.len() as u64).to_le_bytes(), header.as_bytes(), &data].concat()
    }

    fn read(content: &[u8]) -> io::Result<Header> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.safetensors");
        std::fs::write(&path, content).unwrap();
        Header::read(&path)
    }

    fn family(metadata: &Value, name: &str, shape: &[u64]) -> Option<Family> {
        read(&file(metadata, &[(name, shape)])).unwrap().family()
    }

    #[test]
    fn metadata_names_the_family() {
        let base = |name: &str| json!({ "ss_base_model_version": name });
        let other = |name: &str| Family::Other(name.into());
        for (metadata, expected) in [
            (base("zimage"), Family::ZImage),
            (base("sdxl_base_v1-0"), Family::Sdxl),
            (base("qwen_image_2.1"), Family::QwenImage2),
            (base("sd_v1"), other("SD 1.5")),
            (base("wan2.2"), other("wan2.2")),
            (base("flux3_klein"), Family::Flux3Klein),
            (
                json!({"modelspec.architecture": "stable-diffusion-xl-v1-base/lora",
                    "ss_base_model_version": "flux1"}),
                Family::Sdxl,
            ),
            (
                json!({"ss_base_model_version": "sdxl_base_v1-0",
                    "ss_sd_model_name": "ponyDiffusionV6XL.safetensors"}),
                Family::Pony,
            ),
        ] {
            assert_eq!(family(&metadata, "x", &[1]), Some(expected), "{metadata}");
        }
        assert_eq!(family(&base("qwen_image"), "x", &[1]), None, "this could be either version");
        assert_eq!(family(&json!({"modelspec.architecture": 5}), "x", &[1]), None);
    }

    #[test]
    fn tensors_reveal_the_family() {
        let other = |name: &str| Some(Family::Other(name.into()));
        for (name, shape, expected) in [
            (
                "diffusion_model.layers.0.attention.to_k.lora_A.weight",
                vec![4, 3840],
                Some(Family::ZImage),
            ),
            (
                "lora_unet_layers_3_feed_forward_w1.lora_up.weight",
                vec![3840, 4],
                Some(Family::ZImage),
            ),
            ("diffusion_model.layers.0.attention.to_k.lora_A.weight", vec![4, 2304], None),
            (
                "lora_unet_input_blocks_4_1_transformer_blocks_0_attn2_to_k.lora_down.weight",
                vec![8, 2048],
                Some(Family::Sdxl),
            ),
            (
                "model.diffusion_model.input_blocks.4.1.transformer_blocks.0.attn2.to_k.weight",
                vec![640, 2048],
                Some(Family::Sdxl),
            ),
            (
                "unet.down_blocks.1.attentions.0.transformer_blocks.0.attn2.to_k.lora_A.weight",
                vec![8, 768],
                other("SD 1.5"),
            ),
            (
                "lora_unet_down_blocks_1_attentions_0_transformer_blocks_0_attn2_to_k.lora_up.weight",
                vec![640, 768],
                None,
            ),
            ("transformer_blocks.0.attn2.to_k.lora_A.weight", vec![8, 2048], None),
            (
                "transformer.transformer_blocks.0.img_mlp.gate_layer.lora_A.weight",
                vec![8, 4096],
                Some(Family::QwenImage2),
            ),
            ("transformer_blocks.0.img_mlp.net.0.proj.lora_A.weight", vec![8, 3072], other("Qwen")),
            (
                "lora_unet_double_blocks_0_img_attn_qkv.lora_down.weight",
                vec![8, 3072],
                other("Flux"),
            ),
            ("lora_unet_single_blocks_0_linear1.lora_down.weight", vec![8, 3072], other("Flux")),
            (
                "diffusion_model.content_mode_blocks.image.0.q_proj.lora_A.weight",
                vec![8, 4096],
                Some(Family::Flux3Klein),
            ),
            (
                "lora_unet_single_blocks_3_mlp_in.lora_down.weight",
                vec![8, 4096],
                Some(Family::Flux3Klein),
            ),
        ] {
            assert_eq!(family(&json!({}), name, &shape), expected, "{name} {shape:?}");
        }
    }

    #[test]
    fn damaged_files_are_refused() {
        let good = file(&json!({}), &[("a", &[1]), ("b", &[1])]);
        assert_eq!(read(&good).unwrap().names().len(), 2);
        let huge = [&u64::MAX.to_le_bytes()[..], b"{}"].concat();
        let long = [&(good.len() as u64 - 7).to_le_bytes()[..], &good[8..]].concat();
        for bad in [
            &b""[..],
            b"1234",
            &huge,
            &long,
            &good[..good.len() - 1],
            &[&good[..], b"x"].concat(),
            b"\x02\0\0\0\0\0\0\0{}",
            b"\x02\0\0\0\0\0\0\0[]",
            b"\x07\0\0\0\0\0\0\0{\"a\":1}",
        ] {
            assert!(read(bad).is_err(), "{bad:?}");
        }
    }
}
