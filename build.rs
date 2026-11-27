fn main() {
    println!("cargo:rerun-if-changed=native");
    let mut build = cc::Build::new();
    match std::env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "macos" => {
            build.file("native/macos.m").flag("-fobjc-arc");
            for framework in ["AppKit", "Carbon"] {
                println!("cargo:rustc-link-lib=framework={framework}");
            }
            build.compile("mikra_ui");
        }
        "linux" => {
            let libraries = ["gtk4-layer-shell-0", "gtk4"].map(|package| {
                pkg_config::Config::new().cargo_metadata(false).probe(package).unwrap_or_else(|error| {
                    panic!("Install the Fedora gtk4-devel and gtk4-layer-shell-devel packages: {error}")
                })
            });
            for path in libraries.iter().flat_map(|library| &library.include_paths) {
                build.include(path);
            }
            build.file("native/linux.c").compile("mikra_ui");
            for library in libraries {
                for path in library.link_paths {
                    println!("cargo:rustc-link-search=native={}", path.display());
                }
                for name in library.libs {
                    println!("cargo:rustc-link-lib=dylib={name}");
                }
            }
        }
        platform => panic!("Mikra does not support {platform}"),
    }
}
