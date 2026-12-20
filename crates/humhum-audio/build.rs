fn main() {
    println!("cargo:rerun-if-changed=native");
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .opt_level(2)
        .flag_if_supported("/EHsc")
        .include("native")
        .file("native/stretch.cpp")
        .compile("humhum_stretch");
}
