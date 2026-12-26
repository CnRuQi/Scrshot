use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config)
        .expect("Failed to compile Slint UI definitions");

    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=resources/app.rc");
    println!("cargo:rerun-if-changed=resources/app.ico");
    println!("cargo:rerun-if-changed=resources/scrshot.manifest");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
        let res_obj = out_dir.join("scrshot_res.o");
        let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR missing"));
        let inc_dir = manifest_dir.join("resources");

        let status = Command::new("windres")
            .current_dir(&inc_dir)
            .arg("--use-temp-file")
            .arg("-i")
            .arg("app.rc")
            .arg("-I")
            .arg(".")
            .arg("-o")
            .arg(&res_obj)
            .arg("-O")
            .arg("coff")
            .arg("--input-format=rc")
            .status()
            .expect("Failed to execute windres");
        assert!(status.success(), "windres failed with status {status}");

        // Link compiled COFF resource object directly into the final binary
        println!("cargo:rustc-link-arg-bins={}", res_obj.display());
    }
}
