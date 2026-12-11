fn main() {
    println!("cargo:rerun-if-changed=../../assets/nova.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/nova.ico");
        let _ = res.compile();
    }
}
