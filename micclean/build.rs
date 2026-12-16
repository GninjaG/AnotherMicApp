fn main() {
    slint_build::compile_with_config(
        "ui/main.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent-dark".into()),
    )
    .unwrap();
    embed_resource::compile("assets/ama.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
