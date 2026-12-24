//! The editor extension in `editor/`, run by Node with a stand-in for the
//! editor and the real `ui` program.

// Rattle's std can't start a program: see html.rs.
#[test]
#[cfg(panic = "unwind")]
fn the_extension_formats_and_translates_with_the_real_program() {
    use std::process::Command;
    // This file is ui/src/tests/editor.rs.
    let folder = std::path::Path::new(file!()).ancestors().nth(3).unwrap();
    let rlib = std::env::current_exe().unwrap().with_file_name("libui.rlib");
    assert!(rlib.exists(), "no {}: run through stack/test.sh", rlib.display());
    let work = std::env::temp_dir().join(format!("ui-editor-{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    let program = work.join(format!("ui{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new("rustc")
        .args(["--edition", "2024", "--crate-name", "ui", "-o"])
        .arg(&program)
        .arg("--extern")
        .arg(format!("ui={}", rlib.display()))
        .arg(folder.join("src/main.rs"))
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new("node")
        .arg(folder.join("editor/test.js"))
        .arg(&program)
        .output()
        .expect("node runs (the stack tests need Node.js)");
    std::fs::remove_dir_all(&work).unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
}
