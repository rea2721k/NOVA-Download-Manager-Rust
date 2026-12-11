use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=../../assets/nova.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/nova.ico");
        let _ = res.compile();
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let dest = out_dir.join("payload.zip");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let workspace_payload = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.join("target").join("payload.zip"));

    println!("cargo:rerun-if-changed=../../target/payload.zip");

    if let Some(src) = workspace_payload {
        if src.exists() {
            fs::copy(&src, &dest).expect("payload.zip kopyalanamadı");
            return;
        }
    }

    // Empty zip fallback so `cargo check` works before Build-Release.cmd packages payload.zip
    let empty_zip: &[u8] = &[
        0x50, 0x4B, 0x05, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    fs::write(&dest, empty_zip).expect("placeholder payload.zip yazılamadı");
}
