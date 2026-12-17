//! Compile only the current host codec adapter.
fn main() {
    println!("cargo:rerun-if-changed=native");
    let mut build = cc::Build::new();
    build.cpp(true).std("c++17");
    match std::env::var("CARGO_CFG_TARGET_OS")
        .expect("Cargo target")
        .as_str()
    {
        "linux" => {
            build.file("native/linux.cpp");
        }
        "macos" => {
            for framework in [
                "VideoToolbox",
                "CoreMedia",
                "CoreVideo",
                "CoreFoundation",
                "AudioToolbox",
            ] {
                println!("cargo:rustc-link-lib=framework={framework}");
            }
            build.file("native/mac.cpp");
        }
        "windows" => {
            for lib in ["ole32", "mfuuid"] {
                println!("cargo:rustc-link-lib={lib}");
            }
            build.file("native/windows.cpp");
        }
        _ => return,
    }
    build.compile("system_media");
}
