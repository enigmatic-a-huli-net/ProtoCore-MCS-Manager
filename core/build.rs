//! Встраивает jar баг-трекера (плагин и мод) в программу.
//! CI собирает их в extras/dist/ перед сборкой менеджера; при локальной сборке без них
//! кладётся пустой файл — тогда менеджер честно скажет, что плагин в эту сборку не встроен.
use std::path::PathBuf;

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("..").join("extras").join("dist");
    for name in ["ProtoCoreReport.jar", "ProtoCoreReport-neoforge.jar"] {
        let src = root.join(name);
        println!("cargo:rerun-if-changed={}", src.display());
        let bytes = std::fs::read(&src).unwrap_or_default();
        std::fs::write(out.join(name), bytes).unwrap();
    }
}
