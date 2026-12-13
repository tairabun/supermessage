use std::{env, fs, path::Path};

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../migrations");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(&dir)
        .expect("core/migrations exists")
        .map(|entry| entry.expect("readable migrations directory").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sql"))
        .collect();
    files.sort();
    let entries: String = files
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .expect("UTF-8 file name");
            let (number, name) = stem.split_once('_').expect("NNNN_<owner>_<slug>.sql");
            assert_eq!(
                number.parse(),
                Ok(index + 1),
                "migration numbers run 1..=N without gaps: {stem}"
            );
            let sql = path.canonicalize().expect("migration path");
            format!(
                "    Migration {{ number: {}, name: {name:?}, sql: include_str!({sql:?}) }},\n",
                index + 1
            )
        })
        .collect();
    let out = Path::new(&env::var("OUT_DIR").expect("OUT_DIR")).join("migrations.rs");
    fs::write(
        out,
        format!("pub static MIGRATIONS: &[Migration] = &[\n{entries}];\n"),
    )
    .expect("write migrations.rs");
}
