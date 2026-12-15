// Links the small scalar STL shim (see src/stl_shim.cpp). The prebuilt
// SpiderMonkey library shipped by mozjs_sys is compiled with a newer MSVC STL
// than the toolset installed here; without these symbols the final link fails.
fn main() {
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++20")
        .opt_level(3)
        .file("src/stl_shim.cpp");
    build.compile("stl_shim");
    println!("cargo:rerun-if-changed=src/stl_shim.cpp");
}
