fn main() {
    println!("cargo:rerun-if-changed=assets/quetchu.ico");
    // Biểu tượng và tên app hiện trong Explorer, Task Manager.
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|o| o == "windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/quetchu.ico").set("ProductName", "Quét Chữ").set("FileDescription", "Quét Chữ").set_language(0x042A);
        r.compile().expect("không gắn được biểu tượng");
    }
}
