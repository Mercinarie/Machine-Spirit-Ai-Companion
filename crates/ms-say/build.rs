// machine-spirit-say.exe ships in the installer's bin\ folder on its own: link the Visual C++
// runtime into it (the Universal CRT stays dynamic; it is part of Windows), so it runs on a
// PC without the VC++ redistributable. Tauri's build does the same for machine-spirit.exe.
// The link arguments apply to this package's own programs only, not to the app using it.
fn main() {
    static_vcruntime::metabuild();
}
