// Stages the interface for embedding: the Electron app's public/ folder, plus the few files its
// index.html loads from ../node_modules (xterm and morphdom), laid out so those links resolve.
use std::path::{Path, PathBuf};

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        let t = to.join(e.file_name());
        if p.is_dir() { copy_dir(&p, &t) } else { std::fs::copy(&p, &t).unwrap(); }
    }
}

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    // The updater compares against CARGO_PKG_VERSION; the installer is named from tauri.conf.json.
    // Different versions would make an update install itself again on every check.
    let conf = std::fs::read_to_string(root.join("tauri.conf.json")).unwrap();
    let conf_ver = conf.split("\"version\"").nth(1).and_then(|r| r.split('"').nth(1)).unwrap_or("");
    let pkg_ver = std::env::var("CARGO_PKG_VERSION").unwrap();
    assert_eq!(conf_ver, pkg_ver, "tauri.conf.json version {conf_ver} differs from Cargo.toml version {pkg_ver}");
    println!("cargo:rerun-if-changed=tauri.conf.json");
    // The interface (public/) and node_modules sit one level up when this crate is the repo's
    // rust/ folder, or in ../session-manager when it's checked out beside the Electron app.
    let app = if root.join("..").join("public").join("index.html").is_file() { root.join("..") } else { root.join("..").join("session-manager") };
    let out = root.join("frontend");
    let _ = std::fs::remove_dir_all(&out);
    copy_dir(&app.join("public"), &out);
    let html = std::fs::read_to_string(app.join("public").join("index.html")).unwrap();
    let re = regex_lite(&html);
    // Bundled under vendor/ (Tauri refuses a frontend folder holding a node_modules folder),
    // with index.html's links rewritten to match.
    for rel in re {
        let src = app.join(&rel);
        let dst = out.join("vendor").join(rel.trim_start_matches("node_modules/"));
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        std::fs::copy(&src, &dst).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
    }
    stage_conpty(&root, &app);
    std::fs::write(out.join("index.html"), html.replace("\"../node_modules/", "\"vendor/")).unwrap();
    println!("cargo:rerun-if-changed={}", app.join("public").display());
    tauri_build::build()
}

/// The node_modules/... paths index.html links to via "../node_modules/...".
fn regex_lite(html: &str) -> Vec<String> {
    let mut v = vec![];
    let mut rest = html;
    while let Some(i) = rest.find("\"../node_modules/") {
        let s = &rest[i + 4..];
        let end = s.find('"').unwrap();
        v.push(s[..end].to_string());
        rest = &s[end..];
    }
    v
}

/// Windows: the newer ConPTY (conpty.dll + OpenConsole.exe from Microsoft's Windows Terminal, MIT,
/// shipped inside node-pty) goes next to the app, where portable-pty loads it instead of the one
/// built into Windows. The built-in one repaints a terminal that grows taller with only what fit
/// before, leaving empty rows below the output. Staged into conpty-bin/ for the installer
/// (tauri.windows.conf.json) and copied beside the exe for local builds.
fn stage_conpty(root: &Path, app: &Path) {
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let arch = if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") { "win10-arm64" } else { "win10-x64" };
    let base = app.join("node_modules").join("node-pty").join("third_party").join("conpty");
    let Some(src) = std::fs::read_dir(&base).ok().and_then(|rd| rd.flatten().map(|e| e.path().join(arch)).filter(|p| p.join("conpty.dll").is_file()).max()) else {
        println!("cargo:warning=conpty.dll not found under {} (npm install first); using Windows' built-in ConPTY", base.display());
        return;
    };
    let staged = root.join("conpty-bin");
    let _ = std::fs::create_dir_all(&staged);
    // the exe's folder: OUT_DIR is target/[triple/]profile/build/<crate>-<hash>/out
    let exe_dir = std::env::var("OUT_DIR").ok().map(PathBuf::from).and_then(|o| o.ancestors().nth(3).map(|p| p.to_path_buf()));
    for f in ["conpty.dll", "OpenConsole.exe"] {
        let _ = std::fs::copy(src.join(f), staged.join(f));
        if let Some(d) = &exe_dir {
            let _ = std::fs::copy(src.join(f), d.join(f));
        }
    }
    println!("cargo:rerun-if-changed={}", base.display());
}
