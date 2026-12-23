// Port of src/shell-profiles.js: which shells exist, which one a session uses,
// and how a command line is quoted and handed to it.
use parking_lot::Mutex;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ShellProfile {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
}

impl ShellProfile {
    fn new(id: &str, name: &str, path: &str) -> Self {
        ShellProfile { id: id.into(), name: name.into(), path: path.into(), args: None }
    }
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok()
}
fn env_or(k: &str, d: &str) -> String {
    match std::env::var(k) {
        Ok(v) if !v.is_empty() => v,
        _ => d.to_string(),
    }
}
fn exists(p: &str) -> bool {
    !p.is_empty() && Path::new(p).exists()
}
fn join(base: &str, parts: &[&str]) -> String {
    let mut p = PathBuf::from(base);
    for x in parts {
        p.push(x);
    }
    p.to_string_lossy().into_owned()
}

/// Discover available shell profiles on this system.
pub fn discover_shell_profiles() -> Vec<ShellProfile> {
    let mut profiles = Vec::new();
    if cfg!(windows) {
        let comspec = env_or("COMSPEC", r"C:\WINDOWS\system32\cmd.exe");
        if exists(&comspec) {
            profiles.push(ShellProfile::new("cmd", "Command Prompt", &comspec));
        }
        let pf = env_or("ProgramFiles", r"C:\Program Files");
        for p in [join(&pf, &["PowerShell", "7", "pwsh.exe"]), join(&pf, &["PowerShell", "7-preview", "pwsh.exe"])] {
            if exists(&p) {
                profiles.push(ShellProfile::new("pwsh", "PowerShell 7", &p));
                break;
            }
        }
        let ps5 = join(&env_or("SystemRoot", r"C:\WINDOWS"), &["System32", "WindowsPowerShell", "v1.0", "powershell.exe"]);
        if exists(&ps5) {
            profiles.push(ShellProfile::new("powershell", "Windows PowerShell", &ps5));
        }
        for p in git_bash_candidates() {
            if exists(&p) {
                profiles.push(ShellProfile::new("git-bash", "Git Bash", &p));
                break;
            }
        }
        if exists(r"C:\msys64\usr\bin\bash.exe") {
            profiles.push(ShellProfile::new("msys2", "MSYS2", r"C:\msys64\usr\bin\bash.exe"));
        }
        for distro in wsl_distros() {
            profiles.push(ShellProfile {
                id: format!("wsl:{distro}"),
                name: format!("WSL — {distro}"),
                path: "wsl.exe".into(),
                args: Some(vec!["-d".into(), distro]),
            });
        }
    } else {
        let names = [
            ("zsh", "Zsh"), ("bash", "Bash"), ("sh", "POSIX Shell"), ("fish", "Fish"), ("nu", "Nushell"),
            ("pwsh", "PowerShell"), ("dash", "Dash"), ("ksh", "Korn Shell"), ("tcsh", "tcsh"), ("csh", "C Shell"),
        ];
        match std::fs::read_to_string("/etc/shells") {
            Ok(text) => {
                let mut seen = std::collections::HashSet::new();
                for l in text.split('\n').map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
                    if !exists(l) {
                        continue;
                    }
                    let base = basename(l);
                    if !seen.insert(base.clone()) {
                        continue;
                    }
                    let name = names.iter().find(|(k, _)| *k == base).map(|x| x.1.to_string()).unwrap_or_else(|| base.clone());
                    profiles.push(ShellProfile::new(&base, &name, l));
                }
            }
            Err(_) => {
                for (id, name, p) in [("zsh", "Zsh", "/bin/zsh"), ("bash", "Bash", "/bin/bash"), ("sh", "POSIX Shell", "/bin/sh")] {
                    if exists(p) {
                        profiles.push(ShellProfile::new(id, name, p));
                    }
                }
            }
        }
    }
    profiles
}

fn git_bash_candidates() -> Vec<String> {
    vec![
        join(&env_or("ProgramFiles", r"C:\Program Files"), &["Git", "bin", "bash.exe"]),
        join(&env_or("ProgramFiles(x86)", r"C:\Program Files (x86)"), &["Git", "bin", "bash.exe"]),
        // path.join('', ...) in the JS gives a relative path when LOCALAPPDATA is unset
        join(&env("LOCALAPPDATA").unwrap_or_default(), &["Programs", "Git", "bin", "bash.exe"]),
    ]
}

/// `wsl.exe --list --quiet` (UTF-16 output; the JS strips the NULs), 5 s at most.
fn wsl_distros() -> Vec<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        let child = Command::new("wsl.exe")
            .args(["--list", "--quiet"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(0x0800_0000)
            .spawn();
        let Ok(mut child) = child else { return vec![] };
        let started = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(st)) => {
                    if !st.success() {
                        return vec![];
                    }
                    break;
                }
                Ok(None) if started.elapsed() < std::time::Duration::from_secs(5) => std::thread::sleep(std::time::Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return vec![];
                }
            }
        }
        let mut out = Vec::new();
        if let Some(mut so) = child.stdout.take() {
            use std::io::Read;
            let _ = so.read_to_end(&mut out);
        }
        let raw = String::from_utf8_lossy(&out).replace('\0', "");
        raw.split('\n').map(|s| s.trim_end_matches('\r').trim().to_string()).filter(|s| !s.is_empty()).collect()
    }
    #[cfg(not(windows))]
    {
        vec![]
    }
}

static PROFILES: Mutex<Option<Vec<ShellProfile>>> = Mutex::new(None);

pub fn get_shell_profiles() -> Vec<ShellProfile> {
    let mut g = PROFILES.lock();
    if g.is_none() {
        *g = Some(discover_shell_profiles());
    }
    g.clone().unwrap_or_default()
}

/// get-shell-profiles asks for a fresh list each time.
pub fn refresh_shell_profiles() -> Vec<ShellProfile> {
    let fresh = discover_shell_profiles();
    *PROFILES.lock() = Some(fresh.clone());
    fresh
}

pub fn resolve_shell(profile_id: &str) -> ShellProfile {
    if !profile_id.is_empty() && profile_id != "auto" {
        if let Some(p) = get_shell_profiles().into_iter().find(|p| p.id == profile_id) {
            if p.path == "wsl.exe" || exists(&p.path) {
                return p;
            }
        }
    }
    if let Some(sh) = env("SHELL") {
        if exists(&sh) {
            return ShellProfile::new("auto", "Auto", &sh);
        }
    }
    if cfg!(windows) {
        let mut c = git_bash_candidates();
        c.push(r"C:\msys64\usr\bin\bash.exe".into());
        for p in c {
            if exists(&p) {
                return ShellProfile::new("auto", "Auto", &p);
            }
        }
        return ShellProfile::new("auto", "Auto", &env_or("COMSPEC", "powershell.exe"));
    }
    for s in ["/bin/zsh", "/bin/bash", "/bin/sh"] {
        if exists(s) {
            return ShellProfile::new("auto", "Auto", s);
        }
    }
    ShellProfile::new("auto", "Auto", "/bin/sh")
}

/// C:\Users\foo → /mnt/c/Users/foo
pub fn windows_to_wsl_path(win: &str) -> String {
    if win.is_empty() {
        return String::new();
    }
    let n = win.replace('\\', "/");
    let b = n.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/' {
        return format!("/mnt/{}{}", (b[0] as char).to_ascii_lowercase(), &n[2..]);
    }
    n
}

/// path.basename, accepting either separator (as Node's win32 path does).
pub fn basename(p: &str) -> String {
    let s = p.trim_end_matches(['/', '\\']);
    let s = if cfg!(windows) { s.rsplit(['/', '\\']).next() } else { s.rsplit('/').next() };
    s.unwrap_or("").to_string()
}

pub fn is_wsl_shell(path: &str) -> bool {
    let b = basename(path).to_lowercase();
    b == "wsl.exe" || b == "wsl"
}

/// Shell-quote one argv token for the shell family.
pub fn quote_arg_for_shell(shell: &str, value: &str) -> String {
    let base = basename(shell).to_lowercase();
    let bash_like = base.contains("bash") || base.contains("zsh") || base == "sh" || base == "dash" || base == "ksh" || base == "fish" || base == "nu" || is_wsl_shell(shell);
    let powershell = base.contains("powershell") || base.contains("pwsh");
    if bash_like {
        return format!("'{}'", value.replace('\'', "'\\''"));
    }
    if powershell {
        return format!("'{}'", value.replace('\'', "''"));
    }
    // cmd.exe: double-quote, escape " as \" and ^-escape shell metachars
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '&' | '|' | '<' | '>' | '^' | '%' => {
                out.push('^');
                out.push(ch);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn quote_argv_for_shell(shell: &str, argv: &[String]) -> String {
    argv.iter().map(|a| quote_arg_for_shell(shell, a)).collect::<Vec<_>>().join(" ")
}

/// Spawn args for the resolved shell.
pub fn shell_args(shell: &str, cmd: Option<&str>, extra: &[String]) -> Vec<String> {
    let base = basename(shell).to_lowercase();
    let bash_like = base.contains("bash") || base.contains("zsh") || base == "sh";
    let fish = base == "fish";
    let nu = base == "nu";
    let ps = base.contains("powershell") || base.contains("pwsh");
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    if is_wsl_shell(shell) {
        let mut out = extra.to_vec();
        out.extend(v(&["--", "bash", "-l", "-i"]));
        if let Some(c) = cmd.filter(|c| !c.is_empty()) {
            out.push("-c".into());
            out.push(c.into());
        }
        return out;
    }
    if let Some(c) = cmd.filter(|c| !c.is_empty()) {
        let mut out = if bash_like {
            v(&["-l", "-i", "-c"])
        } else if fish || nu {
            v(&["-l", "-c"])
        } else if ps {
            v(&["-NoLogo", "-Command"])
        } else {
            v(&["/C"])
        };
        out.push(c.to_string());
        return out;
    }
    if bash_like || fish || nu {
        return v(&["-l", "-i"]);
    }
    if ps {
        return v(&["-NoLogo", "-NoExit"]);
    }
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(quote_arg_for_shell("/bin/bash", "it's"), "'it'\\''s'");
        assert_eq!(quote_arg_for_shell(r"C:\x\pwsh.exe", "it's"), "'it''s'");
        assert_eq!(quote_arg_for_shell(r"C:\WINDOWS\system32\cmd.exe", r#"a "b" & c%"#), r#""a \"b\" ^& c^%""#);
        assert_eq!(quote_argv_for_shell("wsl.exe", &["a b".into(), "c".into()]), "'a b' 'c'");
    }

    #[test]
    fn args() {
        assert_eq!(shell_args("/bin/zsh", Some("claude x"), &[]), vec!["-l", "-i", "-c", "claude x"]);
        assert_eq!(shell_args("/usr/bin/fish", None, &[]), vec!["-l", "-i"]);
        assert_eq!(shell_args(r"C:\WINDOWS\system32\cmd.exe", Some("x"), &[]), vec!["/C", "x"]);
        assert!(shell_args(r"C:\WINDOWS\system32\cmd.exe", None, &[]).is_empty());
        assert_eq!(shell_args("powershell.exe", None, &[]), vec!["-NoLogo", "-NoExit"]);
        assert_eq!(
            shell_args("wsl.exe", Some("x"), &["--cd".into(), "/mnt/c".into()]),
            vec!["--cd", "/mnt/c", "--", "bash", "-l", "-i", "-c", "x"]
        );
    }

    #[test]
    fn wsl_paths() {
        assert_eq!(windows_to_wsl_path(r"C:\Users\foo"), "/mnt/c/Users/foo");
        assert_eq!(windows_to_wsl_path("/home/x"), "/home/x");
        assert!(is_wsl_shell("wsl.exe"));
        assert!(!cfg!(windows) || is_wsl_shell(r"C:\Windows\System32\WSL.EXE"));
    }
}
