//! Turns failures into sentences for the user. The technical part goes into `detail`.

use std::io;

use lp_core::{ErrorKind, JobError};
use serde_json::Value;

const OUT_OF_MEMORY: &[&str] = &[
    "out of memory",
    "outofmemory",
    "out_of_memory",
    "hsa_status_error_out_of_resources",
    "failed to allocate",
    "cannot allocate memory",
];

/// The exception of our own nodes in `python/nodes`. Its message is a sentence for the user.
const NODE_PROBLEM: &str = "Problem";

pub fn error(kind: ErrorKind, message: impl Into<String>, detail: Option<String>) -> JobError {
    JobError { kind, message: message.into(), detail }
}

pub fn invalid(message: impl Into<String>) -> JobError {
    error(ErrorKind::InvalidWorkflow, message, None)
}

pub fn other(message: impl Into<String>, detail: impl ToString) -> JobError {
    error(ErrorKind::Other, message, Some(detail.to_string()))
}

pub fn not_saved(cause: io::Error) -> JobError {
    other("The result could not be saved. Check that the disk is not full.", cause)
}

pub fn crashed(log_tail: String) -> JobError {
    let message = "The engine stopped unexpectedly while working on this job. Try again; if it \
                   happens every time, use the low memory option or a smaller size.";
    error(ErrorKind::EngineCrashed, message, Some(log_tail))
}

pub fn is_out_of_memory(text: &str) -> bool {
    let text = text.to_lowercase();
    OUT_OF_MEMORY.iter().any(|pattern| text.contains(pattern))
}

/// What to do after running out of graphics memory while making a picture.
pub fn picture_memory_advice(low_memory: bool) -> &'static str {
    if low_memory {
        "The graphics card ran out of memory even with the low memory option. Use a smaller \
         size or fewer images, and close other programs that use the graphics card."
    } else {
        "The graphics card ran out of memory. Try again with the low memory option, or use a \
         smaller size."
    }
}

/// The same for a 3D model. `has_draft` tells whether there is a draft version of the workflow.
pub fn model_memory_advice(has_draft: bool) -> &'static str {
    if has_draft {
        "The graphics card ran out of memory. Close other programs that use it, such as games, and \
         try again. If that does not help, make a draft instead, which needs less memory."
    } else {
        "The graphics card ran out of memory. Close other programs that use it, such as games, and \
         try again."
    }
}

/// The same for the maps of a material. `has_smaller` tells whether they were made at twice the size
/// of the texture, which there is a workflow without.
pub fn maps_memory_advice(has_smaller: bool) -> &'static str {
    if has_smaller {
        "The graphics card ran out of memory. Close other programs that use it, such as games, and \
         try again. If that does not help, make the maps in 1K, which needs less memory."
    } else {
        model_memory_advice(false)
    }
}

/// The same for a training.
pub const TRAINING_MEMORY_ADVICE: &str = "The graphics card ran out of memory. Close other programs that use it, such as games, and go \
     on: nothing up to the last saved step is lost. If that does not help, start again with a \
     smaller picture size.";

/// `failure` is the engine's `execution_error` message.
pub fn execution(failure: &Value, stage: &str, memory_advice: &str) -> JobError {
    let text = |key: &str| failure[key].as_str().unwrap_or_default().trim();
    let (kind, message) = (text("exception_type"), text("exception_message"));
    let traceback: String =
        failure["traceback"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let node = text("node_type");
    let detail = format!("{node}: {kind}: {message}\n\n{traceback}").trim_end().to_owned();

    if is_out_of_memory(kind) || is_out_of_memory(message) {
        return error(ErrorKind::OutOfMemory, memory_advice, Some(detail));
    }
    if kind.rsplit('.').next() == Some(NODE_PROBLEM) && !message.is_empty() {
        return error(ErrorKind::InvalidWorkflow, message, Some(detail));
    }
    let message = format!(
        "Something went wrong during the step \"{stage}\". Try again with other settings; the \
         details show what the engine reported."
    );
    error(ErrorKind::Other, message, Some(detail))
}

/// `answer` is the engine's reply to a job it refused to start.
pub fn rejected(answer: &Value) -> JobError {
    let detail = serde_json::to_string_pretty(answer).ok();
    let problems = answer["node_errors"]
        .as_object()
        .into_iter()
        .flat_map(|nodes| nodes.values())
        .filter_map(|node| node["errors"].as_array())
        .flatten();
    for problem in problems {
        let value = problem["extra_info"]["received_value"].as_str().unwrap_or_default();
        if problem["type"] == "value_not_in_list" && value.ends_with(".safetensors") {
            let message = format!("The model file \"{value}\" is missing. Download it first.");
            return error(ErrorKind::ModelMissing, message, detail);
        }
    }
    let message = "The engine did not accept this job. One of its settings is not valid.";
    error(ErrorKind::InvalidWorkflow, message, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recognises_out_of_memory_from_torch_and_hip() {
        for text in [
            "torch.OutOfMemoryError",
            "HIP out of memory. Tried to allocate 2.00 GiB. GPU 0 has a total capacity of 15.98 GiB",
            "HIP error: hipErrorOutOfMemory",
            "HSA_STATUS_ERROR_OUT_OF_RESOURCES: The runtime failed to allocate the resources",
        ] {
            assert!(is_out_of_memory(text), "{text}");
        }
        assert!(!is_out_of_memory("mat1 and mat2 shapes cannot be multiplied"));
    }

    #[test]
    fn an_execution_error_keeps_the_traceback_as_detail() {
        let failure = json!({"node_type": "KSampler", "exception_type": "ValueError",
            "exception_message": "bad value\n", "traceback": ["line 1\n", "line 2\n"]});
        let error = execution(&failure, "Generate image", "");
        assert_eq!(error.kind, ErrorKind::Other);
        assert!(error.message.contains("\"Generate image\""));
        assert_eq!(error.detail.unwrap(), "KSampler: ValueError: bad value\n\nline 1\nline 2");
    }

    #[test]
    fn our_own_nodes_speak_to_the_user() {
        let failure = json!({"node_type": "LocalpipeTrainLora", "traceback": [],
            "exception_type": "/usr/share/localpipe/python/nodes/localpipe_nodes.shared.Problem",
            "exception_message": "The picture \"inputs/1.png\" is missing.\n"});
        let error = execution(&failure, "Train", "");
        assert_eq!(error.kind, ErrorKind::InvalidWorkflow);
        assert_eq!(error.message, "The picture \"inputs/1.png\" is missing.");
    }

    #[test]
    fn a_rejected_model_file_is_reported_as_missing() {
        let answer = json!({"error": {}, "node_errors": {"unet": {"errors": [
            {"type": "value_not_in_list", "extra_info": {"received_value": "x.safetensors"}}]}}});
        assert_eq!(rejected(&answer).kind, ErrorKind::ModelMissing);
        assert_eq!(rejected(&json!({"error": {}})).kind, ErrorKind::InvalidWorkflow);
    }
}
