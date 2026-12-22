fn main() {
    // GPUI already adds the manifest. This adds the icon and the version that Windows shows in the file's
    // properties; on other systems it does nothing.
    println!("cargo:rerun-if-changed=../../packaging/EasyDemo.rc");
    println!("cargo:rerun-if-changed=../../packaging/EasyDemo.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let numbers: Vec<&str> = version.split(['.', '-']).take(3).collect();
    let packed = format!("{},0", numbers.join(","));
    let icon = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../packaging/EasyDemo.ico");
    let template = std::fs::read_to_string("../../packaging/EasyDemo.rc").unwrap();
    let rc = template
        .replace("EasyDemo.ico", &icon.display().to_string().replace('\\', "\\\\"))
        .replace("VERSION_NUMBERS", &packed)
        .replace("VERSION_TEXT", &version);
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("EasyDemo.rc");
    std::fs::write(&out, rc).unwrap();
    embed_resource::compile(&out, embed_resource::NONE).manifest_optional().unwrap();
}
