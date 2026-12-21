use std::fmt::Write;
use std::path::Path;

fn main() {
    let surfaces = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/fixtures/surfaces");
    println!("cargo:rerun-if-changed={}", surfaces.display());
    let mut names: Vec<_> = std::fs::read_dir(&surfaces)
        .map(|entries| entries.filter_map(Result::ok).map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|extension| extension == "json")).collect())
        .unwrap_or_default();
    names.sort();
    let mut table = String::from("&[");
    for path in names {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        write!(table, "({name:?}, include_str!({:?})),", path.display().to_string()).unwrap_or_default();
    }
    table.push(']');
    let out = std::env::var("OUT_DIR").unwrap_or_default();
    std::fs::write(Path::new(&out).join("surfaces.rs"), table).unwrap_or_default();
    tauri_build::build();
}
