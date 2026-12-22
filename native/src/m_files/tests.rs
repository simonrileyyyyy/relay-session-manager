// Tests on temp folders only.
use super::*;
use crate::m_projects::tests::setup;
use std::path::PathBuf;

fn call(ch: &str, args: Vec<Value>) -> Value {
    handle(ch, &Args(args)).expect("handled").expect("ok")
}

fn tmp(name: &str) -> PathBuf {
    let d = setup().join("files").join(format!("{name}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&d).unwrap();
    // canonical, as realpath returns it
    node::realpath(&d.to_string_lossy()).map(PathBuf::from).unwrap()
}

fn p(d: &std::path::Path) -> String {
    d.to_string_lossy().into_owned()
}

#[test]
fn directory_listing_and_preview() {
    let root = tmp("proj");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("b10.txt"), "ten").unwrap();
    std::fs::write(root.join("b2.txt"), "two").unwrap();
    std::fs::write(root.join("bin.dat"), b"a\0b").unwrap();
    std::fs::write(root.join("pic.png"), [0x89u8, b'P', b'N', b'G']).unwrap();
    std::fs::write(root.join("page.html"), "<p>x</p>").unwrap();
    std::fs::write(root.join("sub").join("in.md"), "# hi").unwrap();
    let r = call("list-project-directory", vec![json!(p(&root)), Value::Null]);
    assert_eq!(r["ok"], true, "{r}");
    let names: Vec<&str> = r["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["sub", "b2.txt", "b10.txt", "bin.dat", "page.html", "pic.png"]);
    let bin = r["entries"].as_array().unwrap().iter().find(|e| e["name"] == "bin.dat").unwrap();
    assert_eq!(bin["viewable"], false);
    assert_eq!(bin["previewType"], Value::Null);
    let png = r["entries"].as_array().unwrap().iter().find(|e| e["name"] == "pic.png").unwrap();
    assert_eq!(png["previewType"], "image");
    let sub = call("list-project-directory", vec![json!(p(&root)), json!("sub")]);
    assert_eq!(sub["entries"][0]["relativePath"], node::join("sub", "in.md"));

    // outside the root is refused
    assert_eq!(call("list-project-directory", vec![json!(p(&root)), json!("..")])["error"], "Path is outside the project folder");
    assert_eq!(call("list-project-directory", vec![json!("rel"), Value::Null])["error"], "Project path must be absolute");
    assert_eq!(call("list-project-directory", vec![json!(p(&root)), json!(p(&root))])["error"], "Invalid project-relative path");
    assert_eq!(call("list-project-directory", vec![json!(p(&root)), json!("b2.txt")])["error"], "Path is not a directory");

    let t = call("read-project-file", vec![json!(p(&root)), json!("b2.txt")]);
    assert_eq!(t["content"], "two");
    assert_eq!(t["previewType"], "text");
    assert!(t["fileUrl"].as_str().unwrap().contains("b2.txt"));
    let i = call("read-project-file", vec![json!(p(&root)), json!("pic.png")]);
    assert_eq!(i["mimeType"], "image/png");
    assert_eq!(i["base64"], "iVBORw==");
    let h = call("read-project-file", vec![json!(p(&root)), json!("page.html")]);
    let url = h["previewUrl"].as_str().unwrap().to_string();
    assert!(url.ends_with("/page.html"), "{url}");
    let b = call("read-project-file", vec![json!(p(&root)), json!("bin.dat")]);
    assert_eq!(b, json!({ "ok": false, "error": "File type cannot be previewed", "code": "PREVIEW_UNAVAILABLE" }));
    let m = call("read-file-for-panel", vec![json!(p(&root.join("missing.txt")))]);
    assert_eq!(m["ok"], false);
    assert_eq!(m["code"], "ENOENT");

    // the preview asset protocol serves only web assets inside the folder
    std::fs::write(root.join("style.css"), "p{}").unwrap();
    std::fs::write(root.join(".secret.css"), "x").unwrap();
    let path = url.split(".localhost").last().unwrap().split("localhost").last().unwrap().to_string();
    let token_path = path.trim_end_matches("page.html");
    assert_eq!(preview_assets::serve("GET", &format!("{token_path}style.css")).0, 200);
    assert_eq!(preview_assets::serve("GET", &format!("{token_path}style.css")).1, Some("text/css"));
    assert_eq!(preview_assets::serve("GET", &format!("{token_path}.secret.css")).0, 403);
    assert_eq!(preview_assets::serve("GET", &format!("{token_path}b2.txt")).0, 403);
    assert_eq!(preview_assets::serve("GET", &format!("{token_path}..%2F..%2Fx.css")).0, 403);
    assert_eq!(preview_assets::serve("POST", &format!("{token_path}style.css")).0, 405);
    assert_eq!(preview_assets::serve("GET", "/nottoken/style.css").0, 404);
    assert_eq!(preview_assets::serve("GET", &format!("{token_path}%E0%A4%A")).0, 404);

    // save
    assert_eq!(call("save-file-for-panel", vec![json!(p(&root.join("b2.txt"))), json!("new")]), json!({ "ok": true }));
    assert_eq!(std::fs::read_to_string(root.join("b2.txt")).unwrap(), "new");
    assert_eq!(call("save-file-for-panel", vec![json!(p(&root.join("nope.txt"))), json!("x")])["error"], "File does not exist");
    // open externally refuses files outside the project root
    let other = tmp("other");
    std::fs::write(other.join("o.txt"), "o").unwrap();
    assert_eq!(call("open-file-externally", vec![json!(p(&other.join("o.txt"))), json!(p(&root))])["error"], "Path is outside the project folder");
    assert_eq!(call("open-file-externally", vec![json!("rel.txt"), Value::Null])["error"], "File path must be absolute");
}

#[test]
fn entries_new_rename_find_grep() {
    let root = tmp("ent");
    let pr = json!(p(&root));
    assert_eq!(call("rl-new-entry", vec![pr.clone(), Value::Null, json!("a:b"), Value::Null])["error"], "Enter a name without / \\ : * ? \" < > |");
    let r = call("rl-new-entry", vec![pr.clone(), Value::Null, json!("src"), json!("folder")]);
    assert_eq!(r["rel"], "src");
    let r = call("rl-new-entry", vec![pr.clone(), json!("src"), json!(" main.rs "), json!("file")]);
    assert_eq!(r["rel"], "src/main.rs");
    assert_eq!(call("rl-new-entry", vec![pr.clone(), json!("src"), json!("main.rs"), Value::Null])["error"], "A file or folder with that name already exists");
    assert_eq!(call("rl-new-entry", vec![pr.clone(), json!(".."), json!("x"), Value::Null])["error"], "Path is outside the project folder");
    std::fs::write(root.join("src").join("main.rs"), "fn main() {\n    let Hello = 1; // héllo\n}\n").unwrap();
    std::fs::create_dir_all(root.join("node_modules")).unwrap();
    std::fs::write(root.join("node_modules").join("main.js"), "hello").unwrap();
    std::fs::write(root.join("mainly.txt"), "hello").unwrap();

    let f = call("rl-find-files", vec![pr.clone(), json!("MAIN")]);
    assert_eq!(f["files"], json!(["mainly.txt", "src/main.rs"]), "both start with the query: shorter first");
    assert_eq!(call("rl-find-files", vec![pr.clone(), json!(" ")]), json!({ "files": [] }));

    let g = call("rl-grep", vec![pr.clone(), json!("hello"), Value::Null]);
    assert_eq!(g["hits"], 2);
    assert_eq!(g["more"], false);
    let files = g["files"].as_array().unwrap();
    assert_eq!(files[0]["rel"], "mainly.txt");
    let m = &files[1]["matches"][0];
    assert_eq!(m["line"], 2);
    assert_eq!(m["hit"], "Hello");
    assert_eq!(m["pre"], "    let ");
    assert_eq!(files[1]["path"], node::join(&p(&root), "src/main.rs"));
    let g = call("rl-grep", vec![pr.clone(), json!("Hello"), json!({ "caseSensitive": true })]);
    assert_eq!(g["hits"], 1);
    let g = call("rl-grep", vec![pr.clone(), json!("héllo"), Value::Null]);
    assert_eq!(g["files"][0]["matches"][0]["col"], 22);
    assert!(call("rl-grep", vec![json!("rel"), json!("x"), Value::Null])["error"].is_string());

    // moving: into a folder, back out, and never over something or into itself
    let mv = |a: &str, b: &str| call("rl-move-entry", vec![pr.clone(), json!(a), json!(b)]);
    assert_eq!(call("rl-new-entry", vec![pr.clone(), Value::Null, json!("box"), json!("directory")])["rel"], "box");
    assert!(root.join("box").is_dir());
    std::fs::write(root.join("box").join("a.txt"), "1").unwrap();
    assert_eq!(mv("box", "src")["ok"], true);
    assert!(root.join("src/box/a.txt").is_file() && !root.join("box").exists());
    assert_eq!(mv("src", "src/box")["error"], "A folder can't go into itself");
    assert_eq!(mv("src/box/a.txt", "")["ok"], true);
    std::fs::write(root.join("src/box/a.txt"), "2").unwrap();
    assert_eq!(mv("a.txt", "src/box")["error"], "A file or folder with that name is already there");
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "1");
    assert_eq!(mv("../x", "")["error"], "Path is outside the project folder");
    // to another folder of the list, and back
    let other = root.join("src/box").to_string_lossy().into_owned();
    std::fs::write(root.join("b.txt"), "3").unwrap();
    assert_eq!(call("rl-move-entry", vec![pr.clone(), json!("b.txt"), json!(""), json!(other)])["ok"], true);
    assert!(root.join("src/box/b.txt").is_file() && !root.join("b.txt").exists());
    assert_eq!(call("rl-move-entry", vec![json!(other), json!("b.txt"), json!("src"), pr.clone()])["ok"], true);
    std::fs::remove_file(root.join("src/b.txt")).unwrap();
    std::fs::remove_file(root.join("a.txt")).unwrap();
    std::fs::remove_dir_all(root.join("src/box")).unwrap();
    // rename through manage-project-entry, with the path checks
    let r = call("manage-project-entry", vec![pr.clone(), json!("mainly.txt"), json!("rename"), json!("renamed.txt")]);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["newRelativePath"], "renamed.txt");
    assert!(root.join("renamed.txt").exists());
    assert_eq!(call("manage-project-entry", vec![pr.clone(), json!("renamed.txt"), json!("rename"), json!("a/b")])["error"], "Enter a file or folder name without path separators");
    assert_eq!(call("manage-project-entry", vec![pr.clone(), json!("renamed.txt"), json!("rename"), json!("src")])["error"], "A file or folder with that name already exists");
    assert_eq!(call("manage-project-entry", vec![pr.clone(), json!("."), json!("rename"), json!("x")])["error"], "The project folder itself cannot be changed");
    assert_eq!(call("manage-project-entry", vec![pr.clone(), json!("../x"), json!("rename"), json!("y")])["error"], "Path is outside the project folder");
    assert_eq!(call("manage-project-entry", vec![pr.clone(), json!("renamed.txt"), json!("explode"), Value::Null])["error"], "Unknown file action");
    assert_eq!(call("manage-project-entry", vec![pr.clone(), json!("renamed.txt"), json!("open-folder"), Value::Null])["error"], "Not a folder");
    let same = call("manage-project-entry", vec![pr.clone(), json!("renamed.txt"), json!("rename"), json!("renamed.txt")]);
    assert_eq!(same["cancelled"], true);
    // trash with a declined confirmation does nothing
    let r = file_management::manage_with(&pr, &json!("renamed.txt"), &json!("trash"), &Value::Null, &|_, _| false).unwrap();
    assert_eq!(r["cancelled"], true);
    assert!(root.join("renamed.txt").exists());

    // rl-read-md
    std::fs::write(root.join("n.md"), "# n").unwrap();
    assert_eq!(call("rl-read-md", vec![json!(p(&root.join("n.md")))]), json!({ "ok": true, "text": "# n" }));
    assert_eq!(call("rl-read-md", vec![json!(p(&root.join("none.md")))]), json!({ "ok": true, "text": "", "missing": true }));
    assert_eq!(call("rl-read-md", vec![json!(p(&root.join("n.txt")))]), json!({ "error": "Not a markdown file" }));
}

#[test]
fn trash_entry_to_recycle_bin() {
    let root = tmp("trash");
    std::fs::write(root.join("gone.txt"), "bye").unwrap();
    let r = call("rl-trash-entry", vec![json!(p(&root)), json!("gone.txt")]);
    assert_eq!(r["ok"], true, "{r}");
    assert!(!root.join("gone.txt").exists());
    assert_eq!(call("rl-trash-entry", vec![json!(p(&root)), json!("")])["error"], "Invalid project-relative path");
}

#[test]
fn git_status_of_a_folder() {
    let root = tmp("gitst");
    let g = |args: &[&str]| {
        let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
        all.extend_from_slice(args);
        assert!(std::process::Command::new("git").args(&all).current_dir(&root).output().unwrap().status.success());
    };
    g(&["init", "-q", "-b", "trunk"]);
    std::fs::write(root.join("a.txt"), "a").unwrap();
    g(&["add", "."]);
    g(&["commit", "-q", "-m", "x"]);
    std::fs::write(root.join("a.txt"), "b").unwrap();
    std::fs::write(root.join("new.txt"), "n").unwrap();
    let r = call("rl-git-status", vec![json!(p(&root))]);
    assert_eq!(r["repo"], true, "{r}");
    assert_eq!(r["branch"], "trunk");
    let files = r["files"].as_array().unwrap();
    assert!(files.iter().any(|f| f["code"] == "M" && f["path"] == node::join(r["top"].as_str().unwrap(), "a.txt")));
    assert!(files.iter().any(|f| f["code"] == "U"));
    let nogit = tmp("nogit2");
    assert_eq!(call("rl-git-status", vec![json!(p(&nogit))]), json!({ "repo": false }));
}

#[test]
fn terminal_file_references() {
    let root = tmp("links");
    let proj = tmp("links-proj");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src").join("a.ts"), "x").unwrap();
    std::fs::create_dir_all(proj.join("src")).unwrap();
    std::fs::write(proj.join("src").join("a.ts"), "y").unwrap();
    std::fs::write(proj.join("only.md"), "y").unwrap();
    let abs = p(&root.join("src").join("a.ts"));
    let r = call(
        "resolve-terminal-files",
        vec![json!([format!("{abs}:3:4"), "src/a.ts:2", "only.md", "nothing.txt", 5]), json!({ "cwd": p(&root), "projectRoot": p(&proj) })],
    );
    assert_eq!(r[0]["filePath"], abs);
    assert_eq!(r[0]["line"], 3);
    assert_eq!(r[0]["column"], 4);
    assert_eq!(r[0]["size"], 1);
    assert_eq!(r[1]["choices"].as_array().unwrap().len(), 2);
    assert_eq!(r[1]["choices"][0]["label"], "Session working directory");
    assert_eq!(r[1]["choices"][1]["line"], 2);
    assert_eq!(r[2]["label"], "Project folder");
    assert_eq!(r[3], Value::Null);
    assert_eq!(r[4], Value::Null);
    let many: Vec<Value> = (0..33).map(|_| json!("x")).collect();
    assert_eq!(call("resolve-terminal-files", vec![json!(many), Value::Null]), json!([]));
}

#[test]
fn watch_file_events() {
    let root = tmp("watch");
    let f = root.join("w.txt");
    std::fs::write(&f, "1").unwrap();
    assert_eq!(call("watch-file", vec![json!(p(&f))]), json!({ "ok": true }));
    assert_eq!(call("watch-file", vec![json!(p(&f))]), json!({ "ok": true }));
    std::thread::sleep(Duration::from_millis(200));
    std::fs::write(&f, "2").unwrap();
    let mut seen = false;
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        if FILE_EVENTS.lock().iter().any(|x| *x == p(&f)) {
            seen = true;
            break;
        }
    }
    assert!(seen, "file-changed was emitted");
    assert_eq!(call("unwatch-file", vec![json!(p(&f))]), json!({ "ok": true }));
    assert_eq!(call("watch-file", vec![json!(p(&root.join("missing.txt")))])["ok"], false);
}
