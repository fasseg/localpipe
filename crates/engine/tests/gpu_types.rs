//! `scripts/gpu-types.sh`, which chooses the ROCm kernels that the setup installs.

use std::path::Path;
use std::process::Command;

/// Runs the script on a computer with these `gfx_target_version`s. The processor has version 0.
fn gpu_types(versions: &[u32]) -> Result<String, String> {
    let nodes = tempfile::tempdir().unwrap();
    for (number, version) in versions.iter().enumerate() {
        let node = nodes.path().join(number.to_string());
        std::fs::create_dir(&node).unwrap();
        let text = format!("simd_count 120\ngfx_target_version {version}\nvendor_id 4098\n");
        std::fs::write(node.join("properties"), text).unwrap();
    }
    run(nodes.path())
}

fn run(nodes: &Path) -> Result<String, String> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/gpu-types.sh");
    let output = Command::new("bash").arg(script).arg(nodes).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    if output.status.success() { Ok(text(output.stdout)) } else { Err(text(output.stderr)) }
}

#[test]
fn names_the_type_of_a_card() {
    for (version, name) in [
        (110001, "gfx1101\n"),
        (110000, "gfx1100\n"),
        (100300, "gfx1030\n"),
        (120001, "gfx1201\n"),
        (110501, "gfx1151\n"),
        (90010, "gfx90a\n"),
        (90402, "gfx942\n"),
    ] {
        assert_eq!(gpu_types(&[0, version]).as_deref(), Ok(name));
    }
}

#[test]
fn names_all_usable_cards_once() {
    // 100306 is the small graphics unit in many Ryzen processors.
    let types = gpu_types(&[0, 110001, 110000, 110001, 100306]);
    assert_eq!(types.as_deref(), Ok("gfx1100\ngfx1101\n"));
}

#[test]
fn says_in_one_line_why_there_is_no_usable_card() {
    let unsupported = gpu_types(&[0, 100301]).unwrap_err();
    assert!(unsupported.contains("does not support this graphics card (gfx1031)"), "{unsupported}");
    let none = gpu_types(&[0]).unwrap_err();
    assert!(none.starts_with("No AMD graphics card found."), "{none}");
    assert_eq!(run(Path::new("/does/not/exist")).unwrap_err(), none);
    // The app shows only the last line of a failed setup.
    assert!(unsupported.lines().count() == 1 && none.lines().count() == 1);
}
