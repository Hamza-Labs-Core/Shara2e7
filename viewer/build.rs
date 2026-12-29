// SPDX-License-Identifier: MPL-2.0
// The desktop executable also runs outside an application bundle.
fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS");
    if target_os.as_deref() == Ok("macos") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rerun-if-changed=Microphone.plist");
        println!(
            "cargo:rustc-link-arg-bin=shara2e7=-Wl,-sectcreate,__TEXT,__info_plist,{dir}/Microphone.plist"
        );
    } else if target_os.as_deref() == Ok("windows") {
        // Unoptimized debug builds construct Slint's generated EditorWindow
        // component tree on the stack; raise Windows' 1 MiB PE default to 16 MiB.
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg=/STACK:16777216");
        } else {
            println!("cargo:rustc-link-arg=-Wl,--stack,16777216");
        }
    }
}
