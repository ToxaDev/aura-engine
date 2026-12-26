//! The rules shipped in the interface (`desktop-app/src/rules/*.js`) built
//! in as the ones used when no pack or folder gives newer ones.
use std::fmt::Write;

fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../desktop-app/src/rules");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "js")).collect())
        .unwrap_or_default();
    names.sort();
    let mut out = String::from("pub static BUILTIN: &[(&str, &str)] = &[\n");
    for p in &names {
        println!("cargo:rerun-if-changed={}", p.display());
        let n = p.file_name().unwrap().to_string_lossy();
        let _ = writeln!(out, "    ({n:?}, include_str!({:?})),", p.canonicalize().unwrap().display().to_string().trim_start_matches(r"\\?\"));
    }
    out.push_str("];\n");
    std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("builtin.rs"), out).unwrap();
}
