fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/player.slint", config).unwrap();
    embed_resource::compile("kplayer.rc", embed_resource::NONE).manifest_required().unwrap();
}
