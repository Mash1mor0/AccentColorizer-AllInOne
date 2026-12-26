fn main() {
    println!("cargo:rerun-if-changed=ui/main.slint");
    let settings = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/main.slint", settings)
        .expect("compile the AccentColorizer window");
}
