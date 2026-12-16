// git.js: the few git commands Relay runs itself, for project worktrees.
//
// Every call passes an argv array to git, never a shell, so a path or branch name can
// never be read as shell syntax. Errors carry git's stderr as their message.
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_BUFFER: usize = 4 * 1024 * 1024;

/// Every git call: never hang on a credential prompt, never take the index lock just to
/// refresh stat data, and messages in English, since some errors are recognised by their text.
fn command(args: &[&str], cwd: Option<&Path>) -> Command {
    let mut c = Command::new("git");
    c.args(args).env("GIT_TERMINAL_PROMPT", "0").env("GIT_OPTIONAL_LOCKS", "0").env("LC_ALL", "C");
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Run git; Ok(trimmed stdout) or Err(trimmed stderr / failure text).
pub fn run(args: &[&str], cwd: &str) -> Result<String, String> {
    let dir = if cwd.is_empty() { None } else { Some(Path::new(cwd)) };
    let out = command(args, dir).stdin(Stdio::null()).output().map_err(|e| {
        let m = e.to_string();
        if m.trim().is_empty() { format!("git {} failed", args.first().unwrap_or(&"")) } else { m }
    })?;
    if out.stdout.len() > MAX_BUFFER {
        return Err("stdout maxBuffer length exceeded".into());
    }
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            let m = format!("Command failed: git {}", args.join(" "));
            if m.trim().is_empty() { format!("git {} failed", args.first().unwrap_or(&"")) } else { m }
        } else {
            err
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Run git with a time limit and an output cap; raw stdout, or None on any failure
/// (main.js rl-git-status: execFile with { timeout, maxBuffer }).
pub fn run_raw_timeout(args: &[&str], timeout: Duration, max: usize) -> Option<String> {
    let mut child = command(args, None).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {
                if started.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => break None,
        }
    };
    let buf = reader.join().ok()?;
    let status = status?;
    if !status.success() || buf.len() > max {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

pub fn is_git_repo(dir: &str) -> bool {
    matches!(run(&["rev-parse", "--is-inside-work-tree"], dir), Ok(s) if s == "true")
}

/// Top-level directory of the checkout that contains dir. Err outside a repo.
pub fn repo_root(dir: &str) -> Result<String, String> {
    run(&["rev-parse", "--show-toplevel"], dir)
}

pub fn branch_exists(repo: &str, name: &str) -> bool {
    run(&["rev-parse", "--verify", "--quiet", &format!("refs/heads/{name}")], repo).is_ok()
}

/// A value that git would read as an option instead of a name.
fn refuse_option_like(value: &str, label: &str) -> Result<(), String> {
    if value.starts_with('-') {
        return Err(format!("{label} cannot start with \"-\""));
    }
    Ok(())
}

/// Check the branch out at target_path, creating the branch from HEAD if needed.
pub fn worktree_add(repo: &str, target_path: &str, branch: &str) -> Result<(), String> {
    refuse_option_like(branch, "Branch")?;
    if branch_exists(repo, branch) {
        run(&["worktree", "add", target_path, branch], repo)?;
        return Ok(());
    }
    run(&["worktree", "add", "-b", branch, target_path], repo)?;
    Ok(())
}

/// Remove a worktree. Refuses a dirty one unless force; the branch always stays.
pub fn worktree_remove(repo: &str, target_path: &str, force: bool) -> Result<(), String> {
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(target_path);
    run(&args, repo)?;
    let _ = run(&["worktree", "prune"], repo);
    Ok(())
}

/// True when git refused to remove a worktree because it has local changes.
pub fn is_dirty_worktree_error(message: &str) -> bool {
    let m = message.to_lowercase();
    ["modified or untracked", "use --force", "uncommitted", "contains modified"].iter().any(|k| m.contains(k))
}

pub struct Status {
    pub branch: String,
    pub dirty: bool,
    pub ahead: Option<i64>,
    pub behind: Option<i64>,
}

/// Branch, whether anything is modified or untracked, and ahead/behind upstream.
pub fn status(dir: &str) -> Result<Status, String> {
    let branch = run(&["rev-parse", "--abbrev-ref", "HEAD"], dir)?;
    let porcelain = run(&["status", "--porcelain"], dir)?;
    let mut ahead = None;
    let mut behind = None;
    if let Ok(counts) = run(&["rev-list", "--left-right", "--count", "@{upstream}...HEAD"], dir) {
        let nums: Vec<&str> = counts.split_whitespace().collect();
        let b = nums.first().and_then(|x| x.parse::<i64>().ok());
        let a = nums.get(1).and_then(|x| x.parse::<i64>().ok());
        if let (Some(a), Some(b)) = (a, b) {
            ahead = Some(a);
            behind = Some(b);
        }
    }
    Ok(Status { branch, dirty: !porcelain.is_empty(), ahead, behind })
}
