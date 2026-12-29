//! Gives the Windows program its icon (`assets/icons/windows/playford.ico`, made by
//! `assets/icons/make.py`). Other platforms take their icons from the package the
//! app ships in.

fn main() {
    println!("cargo::rerun-if-changed=assets/icons/windows/playford.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icons/windows/playford.ico");
    if let Err(e) = res.compile() {
        // A program without its icon still runs.
        println!("cargo::warning=the Windows icon could not be added: {e}");
    }
}
