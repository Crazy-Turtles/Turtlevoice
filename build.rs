fn main() {
    println!("cargo:rerun-if-env-changed=TURTLEVOICE_FFMPEG");
    let encoder = std::env::var_os("TURTLEVOICE_FFMPEG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "dist/TurtleVoice-quality/ffmpeg.exe".into());
    println!("cargo:rerun-if-changed={}", encoder.display());
    let path = encoder
        .canonicalize()
        .expect("Set TURTLEVOICE_FFMPEG to an x64 FFmpeg executable at build time");
    println!("cargo:rustc-env=TV_EMBEDDED_ENCODER={}", path.display());
    let dir = "vendor/speexdsp";
    println!("cargo:rerun-if-changed={dir}");
    let mut build = cc::Build::new();
    build
        .include(format!("{dir}/include"))
        .define("FLOATING_POINT", None)
        .define("USE_SMALLFT", None)
        .define("EXPORT", Some(""))
        .define("_USE_MATH_DEFINES", None)
        .warnings(false);
    for name in ["fftwrap", "smallft", "filterbank", "preprocess", "mdf"] {
        build.file(format!("{dir}/libspeexdsp/{name}.c"));
    }
    build.compile("speex_preprocess");
}
