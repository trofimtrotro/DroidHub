use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/droidlite.rc");
    println!("cargo:rerun-if-changed=assets/droidlite.ico");

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let assets = manifest.join("assets");
    let source = assets.join("droidlite.rc");
    let object = out_dir.join("droidlite-resource.o");

    let status = Command::new("windres")
        .arg("--input")
        .arg(&source)
        .arg("--output")
        .arg(&object)
        .arg("--include-dir")
        .arg(&assets)
        .arg("--target=pe-x86-64")
        .arg("--output-format=coff")
        .status()
        .expect("Для встраивания иконки в droidlite.exe нужен windres (mingw-w64) в PATH");
    assert!(status.success(), "windres не смог собрать ресурс иконки");
    println!("cargo:rustc-link-arg={}", object.display());
}
