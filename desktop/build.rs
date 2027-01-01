fn main() {
    println!("cargo:rerun-if-changed=assets/marsua.ico");
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/marsua.ico");
        res.set("ProductName", "marsua");
        res.set("FileDescription", "Local monitor for Marstek Venus E GEN 3.0");
        res.set("OriginalFilename", "marsua.exe");
        res.compile().expect("Failed to embed Windows icon resource");
    }
}
