fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=nokt.rc");
    println!("cargo:rerun-if-changed=assets/Nokt.ico");
    embed_resource::compile("nokt.rc", embed_resource::NONE).manifest_required()?;
    slint_build::compile("ui/app.slint")?;
    Ok(())
}
