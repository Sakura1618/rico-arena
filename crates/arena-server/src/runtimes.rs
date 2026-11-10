//! Which bot runtimes this machine can run (decision 0009). WebAssembly bots, policies and
//! the built-in bot run inside the server; JavaScript bots need Node.js and Python bots
//! need Python 3 installed. A missing one marks its bots unavailable, with the reason
//! shown in the web app, and everything else works as before.

use std::path::Path;
use std::process::{Command, Stdio};

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Runtime {
    pub ok: bool,
    /// What `--version` printed, when the program was found.
    pub version: String,
    /// Why the runtime cannot be used (empty when `ok`).
    pub reason: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Runtimes {
    pub js: Runtime,
    pub python: Runtime,
}

impl Runtimes {
    /// Whether a bot of this runtime can run, and if not, why.
    pub fn check(&self, runtime: &str) -> Result<(), String> {
        let r = match runtime {
            "js" => &self.js,
            "python" => &self.python,
            _ => return Ok(()),
        };
        if r.ok {
            Ok(())
        } else {
            Err(r.reason.clone())
        }
    }
}

/// The Python command the league uses (`arena-league`'s default).
pub fn python_command() -> Vec<String> {
    if cfg!(windows) {
        vec!["py".into(), "-3".into()]
    } else {
        vec!["python3".into()]
    }
}

/// Runs `program args --version` and returns its first line of output.
fn version_of(program: &str, args: &[String]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    // Python 2 printed its version on stderr
    let text = if out.stdout.is_empty() {
        out.stderr
    } else {
        out.stdout
    };
    let line = String::from_utf8_lossy(&text)
        .lines()
        .next()?
        .trim()
        .to_string();
    (!line.is_empty()).then_some(line)
}

/// Major and minor version numbers out of "v24.22.1" or "Python 3.13.1".
fn major_minor(text: &str) -> Option<(u32, u32)> {
    let digits = text.trim_start_matches(|c: char| !c.is_ascii_digit());
    let mut parts = digits.split(|c: char| !c.is_ascii_digit());
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

/// The JavaScript runtime imports TypeScript files directly and strips bot types with
/// `module.stripTypeScriptTypes`: unflagged in Node 22.18 and 23.6.
pub fn node_supported(version: &str) -> bool {
    match major_minor(version) {
        Some((major, minor)) => {
            major > 23 || (major == 23 && minor >= 6) || (major == 22 && minor >= 18)
        }
        None => false,
    }
}

pub fn python_supported(version: &str) -> bool {
    matches!(major_minor(version), Some((3, minor)) if minor >= 8)
}

pub fn detect(root: &Path) -> Runtimes {
    let js = match version_of("node", &[]) {
        None => Runtime {
            ok: false,
            version: String::new(),
            reason: "没有找到 Node.js：JavaScript 和 TypeScript bot 需要本机装 Node.js 22.18 以上，装好后重启 RicoArena"
                .into(),
        },
        Some(v) if !node_supported(&v) => Runtime {
            ok: false,
            reason: format!("Node.js 版本是 {v}，JavaScript 和 TypeScript bot 需要 22.18 以上，升级后重启 RicoArena"),
            version: v,
        },
        Some(v) if !root.join("runtime/js/node_modules/acorn").is_dir() => Runtime {
            ok: false,
            reason: "JavaScript 运行时的依赖没装：npm ci --prefix runtime/js".into(),
            version: v,
        },
        Some(v) => Runtime {
            ok: true,
            version: v,
            reason: String::new(),
        },
    };
    let py = python_command();
    let python = match version_of(&py[0], &py[1..]) {
        None => Runtime {
            ok: false,
            version: String::new(),
            reason: format!(
                "没有找到 Python 3（{}）：Python bot 需要本机装 Python 3.8 以上，装好后重启 RicoArena",
                py.join(" ")
            ),
        },
        Some(v) if !python_supported(&v) => Runtime {
            ok: false,
            reason: format!("Python 版本是 {v}，Python bot 需要 3.8 以上，升级后重启 RicoArena"),
            version: v,
        },
        Some(v) => Runtime {
            ok: true,
            version: v,
            reason: String::new(),
        },
    };
    Runtimes { js, python }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_versions() {
        assert!(node_supported("v24.22.1"));
        assert!(node_supported("v22.18.0"));
        assert!(node_supported("v23.6.0"));
        assert!(!node_supported("v22.17.1"));
        assert!(!node_supported("v23.5.0"));
        assert!(!node_supported("v20.19.0"));
        assert!(!node_supported("garbage"));
    }

    #[test]
    fn python_versions() {
        assert!(python_supported("Python 3.13.1"));
        assert!(python_supported("Python 3.8.10"));
        assert!(!python_supported("Python 3.7.9"));
        assert!(!python_supported("Python 2.7.18"));
    }
}
