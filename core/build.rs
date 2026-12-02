//! Встраивает jar баг-трекера (плагин и сборки мода) в программу.
//! CI собирает их в extras/dist/ перед сборкой менеджера. Генерируется таблица
//! `EMBEDDED: &[(имя файла, байты)]`; чего нет — того просто нет в таблице,
//! и менеджер честно скажет, что для этой версии сборка не встроена.
use std::path::PathBuf;

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("..").join("extras").join("dist");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut names: Vec<String> = std::fs::read_dir(&root)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("ProtoCoreReport") && n.ends_with(".jar"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut code = String::from("pub static EMBEDDED: &[(&str, &[u8])] = &[\n");
    for n in &names {
        let src = root.join(n);
        println!("cargo:rerun-if-changed={}", src.display());
        let dst = out.join(n);
        std::fs::copy(&src, &dst).unwrap();
        code.push_str(&format!("    ({n:?}, include_bytes!({:?})),\n", dst.display().to_string()));
    }
    code.push_str("];\n");
    std::fs::write(out.join("embedded_jars.rs"), code).unwrap();
}
