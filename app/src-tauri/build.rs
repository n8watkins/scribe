fn main() {
    // The integration tests (tests/*.rs) build Tauri mock apps, which load
    // Common Controls v6 entry points; without the app manifest a Windows
    // test executable fails to start (STATUS_ENTRYPOINT_NOT_FOUND).
    // tauri-build 2.8 and later links the manifest into every target, test
    // executables included, so nothing more is needed here (embedding a
    // second copy fails the link with a duplicate MANIFEST resource).
    tauri_build::build()
}
