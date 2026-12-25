// Compiles ../companion_ui/ui/lookup.slint, the window over the game. The markup imports the design tokens, the shared components and the shared shell by name.
use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    // Slint's compiler recurses deeper than the default build-script stack on Windows for the shared components.
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(build)
        .unwrap()
        .join()
        .unwrap();
}

fn build() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=slint-project.json");
    println!("cargo::rerun-if-changed=../companion_ui/ui/lookup.slint");
    println!("cargo::rerun-if-changed=../companion_ui/ui/pages.slint");
    println!("cargo::rerun-if-changed=../companion_ui/ui/shared.slint");
    println!("cargo::rerun-if-changed=translations");
    let libraries = HashMap::from([
        ("rimelight_design", rimelight_design::UI_DIR),
        ("rimelight_ui", rimelight_ui::UI_DIR),
    ]);
    let libraries = libraries.into_iter();
    let config = slint_build::CompilerConfiguration::new()
        .with_library_paths(
            libraries
                .map(|(name, dir)| (name.to_owned(), PathBuf::from(dir)))
                .collect(),
        )
        .with_bundled_translations("translations")
        // The translations name each text once, not once for every component that has it.
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_debug_info(false);
    slint_build::compile_with_config("slint-project.json", config)
        .expect("slint: lookup.slint failed to compile");
}
