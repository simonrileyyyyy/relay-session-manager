use std::path::{Path, PathBuf};

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    stage_conpty(&root);
    #[cfg(windows)]
    {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon/icon.ico").set("ProductName", "Relay").set("FileDescription", "Relay");
        if let Err(e) = r.compile() { println!("cargo:warning=no icon in the exe: {e}"); }
    }
    println!("cargo:rerun-if-changed=assets/icon/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
}

/// Windows: the newer ConPTY (conpty.dll + OpenConsole.exe from Microsoft's Windows Terminal, MIT,
/// kept in conpty-bin/) goes next to the app, where portable-pty loads it instead of the one built
/// into Windows. The built-in one repaints a terminal that grows taller with only what fit before,
/// leaving empty rows below the output. The installer takes it from conpty-bin/ too.
fn stage_conpty(root: &Path) {
    // the copies are for x64; on other machines Windows' built-in one is used
    if std::env::var("CARGO_CFG_WINDOWS").is_err() || std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("x86_64") {
        return;
    }
    let src = root.join("conpty-bin");
    // the exe's folder: OUT_DIR is the one holding cargo's build folder (its depth differs between cargo versions)
    let exe_dir = std::env::var("OUT_DIR").ok().map(PathBuf::from).and_then(|o| o.ancestors().find(|p| p.file_name().is_some_and(|n| n == "build")).and_then(|p| p.parent()).map(|p| p.to_path_buf()));
    for f in ["conpty.dll", "OpenConsole.exe"] {
        if !src.join(f).is_file() { panic!("{} is missing", src.join(f).display()); }
        if let Some(d) = &exe_dir { let _ = std::fs::copy(src.join(f), d.join(f)); }
    }
    println!("cargo:rerun-if-changed=conpty-bin");
}
