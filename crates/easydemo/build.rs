fn main() {
    // GPUI already adds the manifest. This adds the icon; on other systems it does nothing.
    println!("cargo:rerun-if-changed=../../packaging/EasyDemo.rc");
    println!("cargo:rerun-if-changed=../../packaging/EasyDemo.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("../../packaging/EasyDemo.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
}
