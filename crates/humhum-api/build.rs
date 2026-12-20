fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=../../proto/humhum.proto");
    let protoc_path = protoc_bin_vendored::protoc_bin_path()?;
    // Rust 2024 requires unsafe for process-wide environment variable mutation.
    unsafe {
        std::env::set_var("PROTOC", protoc_path);
    }
    tonic_prost_build::configure()
        .type_attribute(
            ".humhum.v1.ProjectVersion",
            "#[derive(serde::Serialize, serde::Deserialize)]",
        )
        .type_attribute(".humhum.v1.WaveformClip", "#[derive(serde::Serialize)]")
        .type_attribute(".humhum.v1.WaveformReply", "#[derive(serde::Serialize)]")
        .type_attribute(".humhum.v1.WaveformRequest", "#[derive(serde::Deserialize)]")
        .compile_protos(&["../../proto/humhum.proto"], &["../../proto"])?;
    Ok(())
}
