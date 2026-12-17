use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    for asset in ["app.rc", "app.ico", "app.manifest"] {
        println!("cargo:rerun-if-changed=assets/{asset}");
    }
    println!("cargo:rerun-if-changed=Cargo.toml");

    // Generate resources outside the source tree. RC resolves both files in OUT_DIR.
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = env!("CARGO_PKG_VERSION");
    let numeric = [env!("CARGO_PKG_VERSION_MAJOR"), env!("CARGO_PKG_VERSION_MINOR"), env!("CARGO_PKG_VERSION_PATCH")];
    let file_version = format!("{},0", numeric.join(","));
    let rc = include_str!("assets/app.rc").replace("@FILE_VERSION@", &file_version).replace("@VERSION@", version);
    let manifest = include_str!("assets/app.manifest").replace("@VERSION@", &numeric.join("."));
    fs::write(out.join("app.rc"), rc).expect("generar recursos de Windows");
    fs::write(out.join("generated.manifest"), manifest).expect("generar manifiesto de Windows");
    fs::copy("assets/app.ico", out.join("app.ico")).expect("copiar ícono");

    embed_resource::compile(out.join("app.rc"), embed_resource::NONE)
        .manifest_required()
        .expect("recursos de Windows (ícono, versión, manifiesto)");
}
