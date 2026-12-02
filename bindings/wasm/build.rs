fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32")
        && std::env::var("PROFILE").as_deref() == Ok("debug")
    {
        // Match the native development stack for unoptimized dispatch futures.
        println!("cargo:rustc-link-arg-cdylib=-zstack-size=8388608");
    }
}
