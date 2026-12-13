fn main() {
    println!("cargo:rerun-if-changed=native/macos-info.plist");
    match std::env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "macos" => {
            let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
            println!("cargo:rustc-link-arg=-Wl,-sectcreate,__TEXT,__info_plist,{root}/native/macos-info.plist");
            for framework in [
                "AppKit",
                "ApplicationServices",
                "Carbon",
                "AVFoundation",
                "AudioToolbox",
                "CoreAudio",
                "CoreFoundation",
            ] {
                println!("cargo:rustc-link-lib=framework={framework}");
            }
            println!("cargo:rustc-link-lib=objc");
        }
        "linux" => {
            // Layer Shell must be loaded before GTK for Wayland interposition.
            for lib in [
                "gtk4-layer-shell",
                "gtk-4",
                "gio-2.0",
                "gobject-2.0",
                "glib-2.0",
            ] {
                println!("cargo:rustc-link-lib={lib}");
            }
        }
        platform => panic!("Mikra does not support {platform}"),
    }
}
