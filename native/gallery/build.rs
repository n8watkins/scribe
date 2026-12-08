fn main() {
    // The gallery's cells, built on the kit in native/ui/kit. No style:
    // the kit uses no std-widgets.
    slint_build::compile("ui/gallery.slint").expect("the gallery compiles");
}
