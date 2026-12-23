// Tests on temp folders, a temp git repo and a temp database (never the user's data).
use super::*;
use std::path::PathBuf;
use std::sync::Once;

static INIT: Once = Once::new();
static BASE: Lazy<PathBuf> = Lazy::new(|| std::env::temp_dir().join(format!("rrwt-projects-test-{}", std::process::id())));

/// A private data folder, database, projects root, templates, plans and ~/.claude/projects.
pub(crate) fn setup() -> PathBuf {
    INIT.call_once(|| {
        let base = BASE.clone();
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("electron")).unwrap();
        // SAFETY: set once, before any other test thread reads these variables (all go through here).
        unsafe {
            std::env::set_var("RELAY_RUST_DATA_DIR", base.join("data"));
            std::env::set_var("RELAY_DATA_DIR", base.join("electron"));
        }
        m_db::init();
        m_db::set_setting("global", &json!({ "projectsRoot": base.join("Relay").to_string_lossy() }));
        *templates::TEMPLATES_DIR.lock() = Some(base.join("templates").to_string_lossy().into_owned());
        *plan::PLANS_DIR.lock() = Some(base.join("plans").to_string_lossy().into_owned());
        *CLAUDE_PROJECTS_DIR.write() = Some(base.join("claude-projects"));
    });
    BASE.clone()
}

pub(crate) fn call(ch: &str, args: Vec<Value>) -> Value {
    handle(ch, &Args(args)).expect("handled").expect("ok")
}

fn tmpdir(name: &str) -> PathBuf {
    let d = setup().join("work").join(format!("{name}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn p(d: &std::path::Path) -> String {
    d.to_string_lossy().into_owned()
}

fn new_project(name: &str, extra: Value) -> Value {
    let mut spec = json!({ "name": name });
    if let Value::Object(m) = extra {
        for (k, v) in m {
            spec[k] = v;
        }
    }
    let r = call("create-project", vec![spec]);
    assert_eq!(r["ok"], true, "{r}");
    r["project"].clone()
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"];
    all.extend_from_slice(args);
    let out = std::process::Command::new("git").args(&all).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn make_repo(name: &str) -> PathBuf {
    let d = tmpdir(name);
    git(&d, &["init", "-q"]);
    std::fs::write(d.join("README.md"), "hi\n").unwrap();
    std::fs::write(d.join(".gitignore"), ".env\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-q", "-m", "init"]);
    d
}

#[test]
fn slugs_and_encoding() {
    setup();
    assert_eq!(projects::slugify("  Hello, World!! "), "hello-world");
    assert_eq!(projects::slugify("FiveM HUD redesign"), "fivem-hud-redesign");
    assert_eq!(projects::slugify("ÄÖ"), "");
    assert_eq!(projects::slugify(&"a".repeat(70)).len(), 60);
    assert_eq!(encode_project_path("C:\\Users\\x y"), "C--Users-x-y");
    let long = format!("C:\\{}", "a".repeat(250));
    let e = encode_project_path(&long);
    assert!(e.len() > 200 && e.starts_with("C--aaa"));
    assert_eq!(projects::merge_add_dirs("a, b,,", &["b".into(), "c".into()]), "a,b,c");
}

#[test]
fn managed_block_replacement() {
    let block = "<!-- relay:managed -->\nNEW\n<!-- /relay:managed -->\n";
    let (t, ins) = projects::replace_managed("top\n<!-- relay:managed -->\nold\n<!-- /relay:managed -->\nmine\n", block);
    assert!(ins);
    assert_eq!(t, "top\n<!-- relay:managed -->\nNEW\n<!-- /relay:managed -->\nmine\n");
    // an unclosed legacy header does not swallow the later block or the notes between
    let (t, _) = projects::replace_managed("<!-- relay:managed -->\nlegacy\nnotes\n<!-- relay:managed -->\nold\n<!-- /relay:managed -->\r\nafter", block);
    assert_eq!(t, "<!-- relay:managed -->\nlegacy\nnotes\n<!-- relay:managed -->\nNEW\n<!-- /relay:managed -->\nafter");
    // two blocks: the second goes
    let (t, _) = projects::replace_managed("<!-- relay:managed -->a<!-- /relay:managed -->\nx\n<!-- relay:managed -->b<!-- /relay:managed -->\ny", block);
    assert_eq!(t, "<!-- relay:managed -->\nNEW\n<!-- /relay:managed -->\nx\ny");
    let (_, ins) = projects::replace_managed("no markers", block);
    assert!(!ins);
}

#[test]
fn create_update_delete_project() {
    let base = setup();
    let name = format!("Alpha {}", uuid::Uuid::new_v4().simple());
    let proj = new_project(&name, json!({}));
    let root = proj["root"].as_str().unwrap().to_string();
    assert!(root.starts_with(&p(&base.join("Relay"))));
    assert_eq!(proj["slug"], projects::slugify(&name));
    assert_eq!(proj["sharedBranch"], true);
    assert_eq!(proj["status"], "active");
    assert_eq!(proj["addedFiles"], json!([]));
    let brief = std::fs::read_to_string(format!("{root}/CLAUDE.md")).unwrap();
    assert!(brief.starts_with("<!-- relay:managed -->\n<!-- Managed by Relay"));
    assert!(brief.contains(&format!("# {name}\nProject folder: {root}\n")));
    assert!(brief.contains("No folders are attached yet."));
    assert_eq!(brief, std::fs::read_to_string(format!("{root}/AGENTS.md")).unwrap());

    // same name again: the folder exists, so a -2 slug
    let again = new_project(&name, json!({}));
    assert_eq!(again["slug"], format!("{}-2", projects::slugify(&name)));

    assert_eq!(call("create-project", vec![json!({ "name": "  " })])["error"], "Project name is required");
    assert_eq!(call("create-project", vec![json!({ "name": "x", "branchName": "-bad" })])["error"], "Invalid branch name: -bad");
    assert_eq!(call("create-project", vec![json!({ "name": "x", "template": "nope" })])["error"], "Unknown template: nope");
    assert_eq!(call("create-project", vec![json!({ "name": "x", "folders": [{ "path": "rel" }] })])["error"], "Folder path must be absolute");

    let id = proj["id"].as_str().unwrap().to_string();
    // user notes outside the block survive a rename
    std::fs::write(format!("{root}/CLAUDE.md"), format!("{brief}\nMY NOTES\n")).unwrap();
    let r = call("update-project", vec![json!(id), json!({ "name": "Renamed", "status": "done" })]);
    assert_eq!(r["project"]["name"], "Renamed");
    assert_eq!(r["project"]["status"], "done");
    let b2 = std::fs::read_to_string(format!("{root}/CLAUDE.md")).unwrap();
    assert!(b2.contains("# Renamed\n") && b2.ends_with("\nMY NOTES\n"));
    assert_eq!(call("update-project", vec![json!(id), json!({ "status": "zzz" })])["error"], "Unknown status: zzz");
    let future = node::iso_from_ms(node::now_ms() + 3_600_000);
    assert_eq!(call("update-project", vec![json!(id), json!({ "snoozedUntil": future })])["error"], "A finished project cannot be snoozed");
    let r = call("update-project", vec![json!(id), json!({ "status": "active", "snoozedUntil": future })]);
    assert_eq!(r["project"]["snoozedUntil"], future);
    let at = r["project"]["snoozedAt"].clone();
    assert!(at.is_string());
    let r = call("update-project", vec![json!(id), json!({ "snoozedUntil": future })]);
    assert_eq!(r["project"]["snoozedAt"], at, "same wake keeps snoozedAt");
    assert_eq!(call("update-project", vec![json!(id), json!({ "snoozedUntil": "2001-01-01T00:00:00Z" })])["error"], "Wake time must be in the future");
    assert_eq!(call("update-project", vec![json!(id), json!({ "snoozedUntil": 5 })])["error"], "Wake time must be an ISO date");
    let r = call("update-project", vec![json!(id), json!({ "status": "done" })]);
    assert_eq!(r["project"]["snoozedUntil"], Value::Null, "done ends the snooze");
    assert_eq!(call("update-project", vec![json!(id), json!({ "defaultCwd": if cfg!(windows) { "C:\\" } else { "/" } })])["error"], "Folder must be the project folder, an attached folder, or inside one of them");

    let r = call("delete-project", vec![json!(id)]);
    assert_eq!(r, json!({ "ok": true, "root": root }));
    assert!(std::path::Path::new(&root).exists(), "the folder stays");
    assert_eq!(call("delete-project", vec![json!(id)])["error"], "Project not found");
    assert!(EMITTED.lock().iter().any(|(c, a)| c == "projects-changed" && a == &json!(["project"])));
}

#[test]
fn folders_and_default_start() {
    setup();
    let f1 = tmpdir("in-place-1");
    let f2 = tmpdir("in-place-2");
    let proj = new_project("Folders", json!({ "folders": [{ "path": p(&f1) }, { "path": p(&f1) }] }));
    let id = proj["id"].as_str().unwrap().to_string();
    assert_eq!(proj["folders"].as_array().unwrap().len(), 1, "duplicates collapse");
    assert_eq!(proj["defaultCwd"], p(&f1));
    let brief = std::fs::read_to_string(format!("{}/CLAUDE.md", proj["root"].as_str().unwrap())).unwrap();
    assert!(brief.contains(&format!("- {}\n", p(&f1))));

    let r = call("attach-project-folder", vec![json!(id), json!({ "path": p(&f2) })]);
    assert_eq!(r["project"]["folders"][1]["sortOrder"], 1);
    assert_eq!(r["project"]["defaultCwd"], p(&f1), "later folders never move the choice");
    assert_eq!(call("attach-project-folder", vec![json!(id), json!({ "path": p(&f2), "mode": "weird" })])["error"], "Unknown folder mode: weird");

    // a track starting in f1 falls back when f1 is detached
    let sub = f1.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let t = call("create-track", vec![json!(id), json!({ "name": "T", "cwd": p(&sub) })]);
    assert_eq!(t["track"]["cwd"], p(&sub));
    let r = call("detach-project-folder", vec![json!(id), json!(p(&f1)), Value::Null]);
    assert_eq!(r["worktreeRemoved"], false);
    assert_eq!(r["project"]["defaultCwd"], p(&f2), "falls to the next folder");
    assert_eq!(r["project"]["tracks"][0]["cwd"], Value::Null);
    let brief = std::fs::read_to_string(format!("{}/CLAUDE.md", proj["root"].as_str().unwrap())).unwrap();
    assert!(!brief.contains(&format!("- {}\n", p(&f1))) && brief.contains(&format!("- {}\n", p(&f2))));

    // launch context: started in f2, the project folder is an extra directory
    let lc = launch_context(&id, &p(&f2)).unwrap();
    assert_eq!(lc["addDirs"], json!([proj["root"]]));
    assert_eq!(lc["env"]["CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD"], "1");
    assert_eq!(lc["worktree"], false);
    let lc = launch_context(&id, proj["root"].as_str().unwrap()).unwrap();
    assert_eq!(lc, json!({ "addDirs": [p(&f2)], "env": { "CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD": "1" }, "worktree": false }));
    assert!(launch_context("no-such-project", "C:\\").is_none());
}

#[test]
fn worktrees_and_env_files() {
    setup();
    let repo = make_repo("repo");
    std::fs::write(repo.join(".env"), "A=1\n").unwrap();
    std::fs::write(repo.join(".env.example"), "A=\n").unwrap();
    std::fs::create_dir_all(repo.join("pkg")).unwrap();
    std::fs::write(repo.join("pkg").join(".env.local"), "B=2\n").unwrap();
    std::fs::create_dir_all(repo.join("node_modules")).unwrap();
    std::fs::write(repo.join("node_modules").join(".env"), "no\n").unwrap();
    let env = call("list-env-files", vec![json!(p(&repo))]);
    let sep = node::SEP;
    assert_eq!(env["files"], json!([".env", ".env.example", format!("pkg{sep}.env.local")]));
    assert_eq!(env["defaults"], json!([".env", format!("pkg{sep}.env.local")]));

    let name = format!("Wt {}", uuid::Uuid::new_v4().simple());
    let r = call(
        "create-project",
        vec![json!({ "name": name, "folders": [{ "path": p(&repo), "mode": "worktree", "copyEnv": [".env", format!("pkg{sep}.env.local"), "../evil"] }] })],
    );
    assert_eq!(r["errors"], json!([]), "{r}");
    let proj = &r["project"];
    let id = proj["id"].as_str().unwrap().to_string();
    let target = node::join(&node::join(proj["root"].as_str().unwrap(), "repos"), &node::basename(&p(&repo)));
    assert_eq!(proj["folders"][0]["path"], target);
    assert_eq!(proj["folders"][0]["mode"], "worktree");
    assert_eq!(proj["folders"][0]["branch"], proj["slug"]);
    assert_eq!(proj["defaultCwd"], target);
    assert!(std::path::Path::new(&target).join("README.md").exists());
    assert_eq!(std::fs::read_to_string(node::join(&target, ".env")).unwrap(), "A=1\n");
    assert!(std::path::Path::new(&node::join(&target, &format!("pkg{sep}.env.local"))).exists());

    // attaching the same repo again is refused
    assert_eq!(call("attach-project-folder", vec![json!(id), json!({ "path": p(&repo), "mode": "worktree" })])["error"], "That repository is already attached on a branch");
    let sub = repo.join("pkg");
    let e = call("attach-project-folder", vec![json!(id), json!({ "path": p(&sub), "mode": "worktree" })]);
    assert!(e["error"].as_str().unwrap().contains("is not the root of a git repository"), "{e}");
    let nogit = tmpdir("nogit");
    assert!(call("attach-project-folder", vec![json!(id), json!({ "path": p(&nogit), "mode": "worktree" })])["error"].as_str().unwrap().ends_with("is not inside a git repository"));

    // launch inside the worktree
    let lc = launch_context(&id, &target).unwrap();
    assert_eq!(lc["worktree"], true);

    // git status of the project's folders
    let gs = call("get-project-git-status", vec![json!(id), json!({ "force": true })]);
    let st = &gs["byPath"][&target];
    assert_eq!(st["git"], true);
    assert_eq!(st["branch"], proj["slug"]);
    assert_eq!(st["ahead"], Value::Null);
    assert_eq!(call("get-folder-git-status", vec![json!(p(&nogit))]), json!({ "git": false }));
    assert_eq!(call("get-project-git-status", vec![json!("nope"), Value::Null])["error"], "Project not found");

    // a dirty worktree is refused, then removed with force; the branch stays
    std::fs::write(node::join(&target, "README.md"), "changed\n").unwrap();
    let r = call("detach-project-folder", vec![json!(id), json!(target), json!({ "removeWorktree": true })]);
    assert_eq!(r["dirty"], true, "{r}");
    let r = call("detach-project-folder", vec![json!(id), json!(target), json!({ "removeWorktree": true, "force": true })]);
    assert_eq!(r["worktreeRemoved"], true, "{r}");
    assert!(!std::path::Path::new(&target).exists());
    assert_eq!(r["project"]["defaultCwd"], Value::Null);
    assert!(git::branch_exists(&p(&repo), proj["slug"].as_str().unwrap()));
}

#[test]
fn tracks_and_assignment() {
    setup();
    let proj = new_project("Tracks", json!({}));
    let id = proj["id"].as_str().unwrap().to_string();
    assert_eq!(call("create-track", vec![json!(id), json!({ "name": "" })])["error"], "Track name is required");
    assert_eq!(call("create-track", vec![json!(id), json!({ "name": "x", "cli": "nope" })])["error"], "Unknown CLI: nope");
    assert_eq!(call("create-track", vec![json!(id), json!({ "name": "x", "cwd": "rel" })])["error"], "Folder must be an absolute path");
    let t1 = call("create-track", vec![json!(id), json!({ "name": " One ", "cli": "claude" })]);
    assert_eq!(t1["track"]["name"], "One");
    assert_eq!(t1["track"]["cli"], "claude");
    assert_eq!(t1["track"]["sessions"], json!([]));
    let t2 = call("create-track", vec![json!(id), json!({ "name": "Two" })]);
    assert_eq!(t2["track"]["sortOrder"], 1);
    let tid = t1["track"]["id"].as_str().unwrap().to_string();
    let u = call("update-track", vec![json!(tid), json!({ "name": "Uno", "sortOrder": "7", "status": "done" })]);
    assert_eq!(u["track"]["name"], "Uno");
    assert_eq!(u["track"]["sortOrder"], 7);
    assert_eq!(u["track"]["status"], "done");
    assert_eq!(call("update-track", vec![json!("nope"), json!({})])["error"], "Track not found");

    // assignment
    assert_eq!(call("set-session-assignment", vec![json!("s1"), json!(id), json!(tid)]), json!({ "ok": true }));
    assert_eq!(call("set-session-assignment", vec![json!("s2"), json!(id), json!("bad")])["error"], "Track not found in that project");
    assert_eq!(call("set-session-assignment", vec![json!(""), json!(id), Value::Null])["error"], "Session id is required");
    assert_eq!(call("set-session-assignment", vec![json!("s3"), json!(id), Value::Null]), json!({ "ok": true }));
    let rec = record_launch_assignment("s4", &json!({ "projectId": id, "trackId": "bad" })).unwrap();
    assert_eq!(rec, json!({ "projectId": id, "trackId": null }));

    let d = call("delete-track", vec![json!(tid), json!({ "archiveSessions": true })]);
    assert_eq!(d["formerTrackName"], "Uno");
    assert_eq!(d["sessionIds"], json!(["s1"]));
    let meta = m_db::rows("SELECT * FROM session_meta WHERE sessionId = 's1'", &[]);
    assert_eq!(meta[0]["trackId"], Value::Null);
    assert_eq!(meta[0]["formerTrackName"], "Uno");
    assert_eq!(meta[0]["archived"], 1);
    assert_eq!(meta[0]["projectId"], id);
    assert_eq!(call("delete-track", vec![json!(tid), Value::Null])["error"], "Track not found");

    // deleting the project clears assignments
    call("delete-project", vec![json!(id)]);
    let meta = m_db::rows("SELECT * FROM session_meta WHERE sessionId = 's3'", &[]);
    assert_eq!(meta[0]["projectId"], Value::Null);
}

#[test]
fn plan_files() {
    setup();
    let proj = new_project("Plans", json!({}));
    let id = proj["id"].as_str().unwrap().to_string();
    let root = proj["root"].as_str().unwrap().to_string();
    let r = call("get-project-plan", vec![json!(id)]);
    assert_eq!(r["hasTracker"], false);
    assert_eq!(r["hasPlan"], false);
    assert_eq!(r["plan"], json!({ "phases": [], "done": 0, "total": 0, "next": null }));
    assert_eq!(call("set-plan-item", vec![json!(id), json!("plan"), json!(0), json!(true)])["error"], "plan-tracker.md does not exist yet");
    assert_eq!(call("append-plan-item", vec![json!(id), json!("todos"), json!("  first ")]), json!({ "ok": true }));
    assert_eq!(std::fs::read_to_string(format!("{root}/todos.md")).unwrap(), "# Plans todos\n\n- [ ] first\n");
    assert_eq!(call("append-plan-item", vec![json!(id), json!("bogus"), json!("x")])["error"], "Unknown file: bogus");
    assert_eq!(call("append-plan-item", vec![json!(id), json!("todos"), json!(" ")])["error"], "Nothing to add");
    assert_eq!(call("set-plan-item", vec![json!(id), json!("todos"), json!(2), json!(true)]), json!({ "ok": true, "text": "first" }));
    assert_eq!(call("set-plan-item", vec![json!(id), json!("todos"), json!(0), json!(true)])["ok"], true, "a heading gets a checkbox");
    assert_eq!(call("set-plan-item", vec![json!(id), json!("todos"), json!(1), json!(true)])["error"], "That line is not a checkbox");
    let e = call("edit-plan-item", vec![json!(id), json!("todos"), json!(2), json!("renamed")]);
    assert_eq!(e, json!({ "ok": true, "text": "renamed", "previous": "first" }));
    assert_eq!(call("edit-plan-item", vec![json!(id), json!("todos"), json!(2), json!("")])["error"], "Nothing to save");
    assert_eq!(call("rl-plan-write", vec![json!(id), json!("plan"), json!("## Phase 1\r\n- [x] a\n- [ ] b\n\n\n")]), json!({ "ok": true }));
    assert_eq!(call("rl-plan-read", vec![json!(id), json!("plan")])["text"], "## Phase 1\n- [x] a\n- [ ] b\n");
    assert_eq!(call("rl-plan-read", vec![json!(id), json!("todos")])["text"], "# [x] Plans todos\n\n- [x] renamed\n");
    let r = call("get-project-plan", vec![json!(id)]);
    assert_eq!(r["plan"]["total"], 1);
    assert_eq!(r["plan"]["phases"][0]["ticked"], 1);
    assert_eq!(r["todos"][0]["text"], "renamed");
    assert_eq!(r["trackerPath"], node::join(&root, "plan-tracker.md"));

    // adopt a plan-mode plan
    let plans = setup().join("plans");
    std::fs::create_dir_all(&plans).unwrap();
    std::fs::write(plans.join("my-plan.md"), "# Plan\n\nDo things\n").unwrap();
    let a = call("adopt-plan", vec![json!(id), json!(if cfg!(windows) { "..\\..\\my-plan.md" } else { "../../my-plan.md" }), Value::Null]);
    assert_eq!(a["planPath"], node::join(&root, "plan.md"));
    assert_eq!(call("adopt-plan", vec![json!(id), json!("my-plan.md"), Value::Null]), json!({ "error": "plan.md already has content", "exists": true }));
    assert_eq!(call("adopt-plan", vec![json!(id), json!("my-plan.md"), json!({ "replace": true })])["ok"], true);
    assert_eq!(call("adopt-plan", vec![json!(id), json!("gone.md"), Value::Null])["error"], "That plan file no longer exists");
    assert_eq!(call("get-project-plan", vec![json!(id)])["hasPlan"], true);
    assert_eq!(call("get-project-plan", vec![json!("nope")])["error"], "Project not found");
}

#[test]
fn plan_watcher_credits_the_running_session() {
    setup();
    let proj = new_project("Watched", json!({}));
    let id = proj["id"].as_str().unwrap().to_string();
    let root = proj["root"].as_str().unwrap().to_string();
    *plan::TEST_RUNNING.lock() = Some((id.clone(), "newest".into()));
    std::fs::write(format!("{root}/plan-tracker.md"), "## Phase 1\n- [ ] a\n").unwrap();
    plan::init_plan_watch();
    plan::refresh_plan_watchers();
    assert!(plan::watching(&id));
    std::thread::sleep(std::time::Duration::from_millis(200));
    // a tick by the page is not credited
    call("set-plan-item", vec![json!(id), json!("plan"), json!(1), json!(true)]);
    std::thread::sleep(std::time::Duration::from_millis(900));
    assert!(store::list_plan_links(&id).is_empty());
    // a tick written by a session is
    std::fs::write(format!("{root}/plan-tracker.md"), "## [x] Phase 1\n- [x] a\n").unwrap();
    let mut links = vec![];
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        links = store::list_plan_links(&id);
        if !links.is_empty() {
            break;
        }
    }
    assert_eq!(links.len(), 1, "{links:?}");
    assert_eq!(links[0]["sessionId"], "newest");
    assert_eq!(links[0]["itemText"], "Phase 1");
    assert_eq!(links[0]["kind"], "ticked");
    assert!(EMITTED.lock().iter().any(|(c, a)| c == "project-plan-changed" && a == &json!([id])));
    assert!(record_plan_link(&id, "todos", "x", "s", "started"));
    assert!(!record_plan_link(&id, "todos", "", "s", "started"));
}

#[test]
fn templates_and_files() {
    let base = setup();
    let t = call("list-templates", vec![]);
    assert_eq!(t["dir"], p(&base.join("templates")));
    let kinds: Vec<&str> = t["templates"].as_array().unwrap().iter().map(|x| x["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["customer", "feature", "research"]);
    assert_eq!(t["templates"][1]["tracks"], json!([{ "name": "Plan", "cli": null }, { "name": "Build", "cli": null }, { "name": "Review", "cli": null }]));

    let proj = new_project("Templated", json!({ "template": "research" }));
    let root = proj["root"].as_str().unwrap().to_string();
    assert!(!proj["tracks"].as_array().unwrap().is_empty());
    let brief = std::fs::read_to_string(format!("{root}/CLAUDE.md")).unwrap();
    assert!(brief.starts_with("<!-- relay:managed -->"));
    assert!(!brief.contains("{{"), "template vars are filled in");
    assert!(std::path::Path::new(&root).join("notes").join("README.md").exists());
    assert!(!std::path::Path::new(&root).join("template.json").exists());

    let id = proj["id"].as_str().unwrap().to_string();
    // the brief
    let r = call("save-project-brief", vec![json!(id), json!("just mine")]);
    assert!(r["content"].as_str().unwrap().starts_with("<!-- relay:managed -->"));
    assert!(r["content"].as_str().unwrap().ends_with("\n\njust mine\n"));
    assert_eq!(call("save-project-brief", vec![json!(id), json!(5)])["error"], "Brief must be text");
    // agent-owned files
    let c = call("create-project-file", vec![json!(id), json!("plan-tracker.md"), Value::Null]);
    assert_eq!(c["created"], true);
    assert_eq!(std::fs::read_to_string(c["filePath"].as_str().unwrap()).unwrap(), "# Templated plan tracker\n\n");
    assert_eq!(call("create-project-file", vec![json!(id), json!("plan-tracker.md"), Value::Null])["created"], false);
    assert_eq!(call("create-project-file", vec![json!(id), json!("../x.md"), Value::Null])["error"], "Not a project file: ../x.md");

    // dropped files
    let src = tmpdir("drop");
    std::fs::write(src.join("brief.pdf"), "pdf").unwrap();
    let r = call("add-project-files", vec![json!(id), json!([p(&src.join("brief.pdf")), p(&src.join("brief.pdf")), "rel.txt", p(&src)])]);
    assert_eq!(r["added"], json!(["brief.pdf"]));
    assert_eq!(r["errors"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(r["errors"][0], "rel.txt: Source path must be absolute");
    assert!(r["errors"][1].as_str().unwrap().ends_with(": Only files can be added"));
    let r = call("add-project-files", vec![json!(id), json!([p(&src.join("brief.pdf"))])]);
    assert_eq!(r["added"], json!(["brief (2).pdf"]));
    assert_eq!(r["files"].as_array().unwrap().len(), 2);
    assert_eq!(r["files"][0]["relativePath"], node::join("added-files", "brief (2).pdf"));
    assert_eq!(call("add-project-files", vec![json!(id), json!([])])["error"], "No files were dropped");

    let recent = call("list-recent-project-files", vec![json!(id)]);
    let names: Vec<&str> = recent["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert!(names.len() <= 5 && !names.contains(&"CLAUDE.md") && names.contains(&"brief (2).pdf"), "{names:?}");

    // the tree shows added files
    let n = projects::load_project_node(&id);
    assert_eq!(n["addedFiles"].as_array().unwrap().len(), 2);
}

#[test]
fn project_tree_files_sessions() {
    setup();
    let f = tmpdir("tree-folder");
    let proj = new_project("Tree", json!({ "folders": [{ "path": p(&f) }] }));
    let id = proj["id"].as_str().unwrap().to_string();
    let track = call("create-track", vec![json!(id), json!({ "name": "T" })]);
    let tid = track["track"]["id"].as_str().unwrap().to_string();
    let root = proj["root"].as_str().unwrap().to_string();
    let sub = format!("{root}{}x", node::SEP);
    let ins = |sid: &str, pp: &str, modified: &str| {
        m_db::exec(
            "INSERT OR REPLACE INTO session_cache (sessionId, folder, projectPath, summary, modified, created, messageCount, runtime) VALUES (?1, 'f', ?2, 's', ?3, ?3, 1, 'claude')",
            &[&sid, &pp, &modified],
        );
    };
    let s1 = format!("t1-{id}");
    let s2 = format!("t2-{id}");
    let s3 = format!("t3-{id}");
    ins(&s1, &sub, "2030-01-01T00:00:00.000Z"); // under the project root by cwd
    ins(&s2, "C:\\elsewhere", "2030-01-02T00:00:00.000Z"); // filed explicitly into the track
    ins(&s3, &p(&f), "2030-01-03T00:00:00.000Z"); // attached folder, not filed: not in the project
    store::set_session_assignment(&s2, Some(&id), Some(&tid));
    m_db::exec("INSERT OR REPLACE INTO search_map (rowid, id, type, folder) VALUES (987654, 'x', 'session', 'f')", &[]);
    let tree = call("get-project-tree", vec![json!(false)]);
    let node_v = tree["projects"].as_array().unwrap().iter().find(|x| x["id"] == id.as_str()).unwrap().clone();
    assert_eq!(node_v["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(node_v["sessions"][0]["sessionId"], s1);
    assert_eq!(node_v["tracks"][0]["sessions"][0]["sessionId"], s2);
    assert_eq!(node_v["sessionCount"], 2);
    assert_eq!(node_v["lastActivity"], "2030-01-02T00:00:00.000Z");
    // the newest active project comes first
    assert_eq!(tree["projects"][0]["id"], id);
    m_db::exec("UPDATE session_meta SET archived = 1 WHERE sessionId = ?1", &[&s2]);
    let tree = call("get-project-tree", vec![json!(false)]);
    let node_v = tree["projects"].as_array().unwrap().iter().find(|x| x["id"] == id.as_str()).unwrap().clone();
    assert_eq!(node_v["sessionCount"], 1, "archived sessions only with showArchived");
}

#[test]
fn add_and_remove_session_folder() {
    let base = setup();
    let dir = tmpdir("added");
    let pp = p(&dir);
    let mut g = m_db::global();
    g["hiddenProjects"] = json!([pp]);
    g["hiddenProjectTimestamps"] = json!({ pp.clone(): 1 });
    m_db::set_setting("global", &g);
    let r = call("add-project", vec![json!(pp)]);
    let folder = encode_project_path(&pp);
    assert_eq!(r, json!({ "ok": true, "folder": folder, "projectPath": pp }));
    let jsonl: Vec<_> = std::fs::read_dir(base.join("claude-projects").join(&folder)).unwrap().flatten().collect();
    assert_eq!(jsonl.len(), 1);
    let line: Value = serde_json::from_str(std::fs::read_to_string(jsonl[0].path()).unwrap().trim()).unwrap();
    assert_eq!(line["cwd"], pp);
    assert!(!m_db::global()["hiddenProjects"].as_array().unwrap().iter().any(|x| x == &json!(pp)));
    assert!(call("add-project", vec![json!(p(&dir.join("missing")))])["error"].as_str().unwrap().starts_with("ENOENT"));

    assert_eq!(call("remove-project", vec![json!(pp)]), json!({ "ok": true }));
    let g = m_db::global();
    assert!(g["hiddenProjects"].as_array().unwrap().iter().any(|x| x == &json!(pp)));
    assert!(g["hiddenProjectTimestamps"][&pp].is_number());
}
