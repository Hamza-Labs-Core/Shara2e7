// SPDX-License-Identifier: MPL-2.0
// The desktop executable also runs outside an application bundle.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rerun-if-changed=Microphone.plist");
        println!(
            "cargo:rustc-link-arg-bin=shara2e7=-Wl,-sectcreate,__TEXT,__info_plist,{dir}/Microphone.plist"
        );
    }
}
