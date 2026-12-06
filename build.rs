fn main() {
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("app.ico");
        res.compile().expect("failed to compile Windows resources");
        let out = std::env::var("OUT_DIR").expect("OUT_DIR missing");
        let object = std::path::Path::new(&out).join("resource.o");
        if object.is_file() {
            println!("cargo:rustc-link-arg={}", object.display());
        }
    }
}
