fn main() {
    // Prefer the SDK's user-mode WaitOnAddress over enclave imports in Windows bindings.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=synchronization");
    }
    tauri_build::build()
}
