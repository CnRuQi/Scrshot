use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config)
        .expect("Failed to compile Slint UI definitions");

    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=resources/app.rc");
    println!("cargo:rerun-if-changed=resources/app.ico");
    println!("cargo:rerun-if-changed=resources/scrshot.manifest");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
        let res_obj = out_dir.join("scrshot_res.o");
        let manifest_dir =
            PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR missing"));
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

        // MinGW-w64 auto-links default-manifest.o (longPathAware + asInvoker), which causes
        // ld `.rsrc merge failure: multiple non-default manifests` alongside scrshot.manifest.
        if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
            if let Ok(output) = Command::new("gcc").arg("-dumpspecs").output() {
                if output.status.success() {
                    let specs = String::from_utf8_lossy(&output.stdout);
                    let mut lines = specs.lines();
                    let mut endfile_line = None;
                    while let Some(line) = lines.next() {
                        if line.trim() == "*endfile:" {
                            endfile_line = lines.next().map(str::to_string);
                            break;
                        }
                    }
                    const TOKEN: &str = "%{!shared:%:if-exists(default-manifest.o%s)}";
                    if let Some(val) = endfile_line {
                        if val.contains(TOKEN) {
                            let stripped = val.replace(TOKEN, "");
                            let specs_path = out_dir.join("no_default_manifest.specs");
                            std::fs::write(&specs_path, format!("*endfile:\n{stripped}\n"))
                                .expect("Failed to write no_default_manifest.specs");
                            println!("cargo:rustc-link-arg-bins=-specs={}", specs_path.display());
                        }
                    }
                }
            }
        }
    }
}
