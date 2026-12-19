// SPDX-License-Identifier: MPL-2.0
//! Compiles the windows of Shara2e7. The Maktab chrome comes from the kit,
//! whose `ui` folder Cargo hands over as `DEP_MAKTAB_KIT_UI_DIR`; the `.slint`
//! files import it as `@maktab-kit/kit.slint`.
fn main() {
    let kit = std::env::var_os("DEP_MAKTAB_KIT_UI_DIR").expect("maktab-kit is a dependency");
    let config = slint_build::CompilerConfiguration::new()
        .with_edition((1, 19))
        .with_library_paths(std::collections::HashMap::from([(
            "maktab-kit".to_string(),
            kit.into(),
        )]))
        // Element names for the tests, which find title-bar controls by their
        // labels; CI runs them on the release build.
        .with_debug_info(true);
    slint_build::compile_with_config("src/app.slint", config).expect("compile the UI");
}
