//! Compile only the current host media adapters.
fn main() {
    println!("cargo:rerun-if-changed=native");
    let mut build = cc::Build::new();
    build.cpp(true).std("c++17");
    match std::env::var("CARGO_CFG_TARGET_OS")
        .expect("Cargo target")
        .as_str()
    {
        "linux" => {
            build
                .file("native/linux.cpp")
                .file("native/audio_linux.cpp");
        }
        "macos" => {
            for framework in [
                "VideoToolbox",
                "CoreMedia",
                "CoreVideo",
                "CoreFoundation",
                "AudioToolbox",
                "AVFoundation",
                "Foundation",
            ] {
                println!("cargo:rustc-link-lib=framework={framework}");
            }
            build.file("native/mac.cpp");
            cc::Build::new()
                .cpp(true)
                .std("c++17")
                .flag("-fobjc-arc")
                .file("native/audio_mac.mm")
                .compile("system_audio");
        }
        "windows" => {
            for lib in ["ole32", "mfuuid"] {
                println!("cargo:rustc-link-lib={lib}");
            }
            build
                .file("native/windows.cpp")
                .file("native/audio_windows.cpp");
        }
        _ => return,
    }
    build.compile("system_media");
}
