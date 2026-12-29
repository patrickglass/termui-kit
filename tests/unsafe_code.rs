//! Where `unsafe` code may be. The compiler refuses it everywhere that does not ask
//! for it; this checks who asks.

use std::fs;
use std::path::{Path, PathBuf};

/// The calls into Windows, and the pseudo-consoles that test them.
const ALLOWED: [&str; 2] = ["src/term/windows_console.rs", "tests/pseudo_console/mod.rs"];

fn rust_files(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

#[test]
fn unsafe_code_is_in_its_two_files_only() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for folder in ["src", "tests", "examples"] {
        rust_files(&root.join(folder), &mut files);
    }
    assert!(files.len() > 40, "only {} files were found", files.len());
    // In two parts, so that this file does not have it.
    let lint = concat!("unsafe", "_code,");
    let mut asking: Vec<String> = files
        .iter()
        .filter(|file| {
            let source = fs::read_to_string(file).unwrap();
            let words: String = source.split_whitespace().collect();
            words.contains(lint) || words.contains(&lint.replace(',', ")"))
        })
        .map(|file| {
            let path = file.strip_prefix(root).unwrap().to_str().unwrap();
            path.replace('\\', "/")
        })
        .collect();
    asking.sort();
    assert_eq!(asking, ALLOWED);

    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    for lint in [
        "unsafe_code = \"deny\"",
        "multiple_unsafe_ops_per_block = \"deny\"",
        "undocumented_unsafe_blocks = \"deny\"",
    ] {
        assert!(manifest.contains(lint), "Cargo.toml has no {lint}");
    }
}
