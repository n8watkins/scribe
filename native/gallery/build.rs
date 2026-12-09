fn main() {
    // The gallery's cells, built on the kit in native/ui/kit. No style:
    // the kit uses no std-widgets. Debug and test builds keep each
    // element's name and type, which the kit's behavior tests need to read
    // the accessibility tree (`tests/kit.rs`); it changes no picture.
    let debug = std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some();
    let config = slint_build::CompilerConfiguration::new().with_debug_info(debug);
    slint_build::compile_with_config("ui/gallery.slint", config).expect("the gallery compiles");
}
