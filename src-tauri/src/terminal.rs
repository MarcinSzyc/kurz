//! What Kurz does, written as the shell commands that would do the same, for the terminal under
//! the tray. Kurz itself calls macOS and Docker directly; these lines say what that amounts to.
//! Kept in memory only: the last `KEEP` lines of this session.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

const KEEP: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Running,
    Ok,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub id: u64,
    /// Unix seconds.
    pub at: i64,
    pub command: String,
    pub status: Status,
    /// Progress while running, the outcome or the error after.
    pub detail: Option<String>,
    pub ms: Option<u64>,
}

#[derive(Default)]
pub struct Terminal {
    lines: Mutex<VecDeque<Line>>,
    next: AtomicU64,
}

impl Terminal {
    pub fn lines(&self) -> Vec<Line> {
        self.lines.lock().unwrap().iter().cloned().collect()
    }

    fn put(&self, line: Line) {
        let mut lines = self.lines.lock().unwrap();
        match lines.iter_mut().find(|l| l.id == line.id) {
            Some(old) => *old = line,
            None => {
                lines.push_back(line);
                if lines.len() > KEEP {
                    lines.pop_front();
                }
            }
        }
    }
}

/// A command shown as running; finish it with `ok` or `failed`.
pub struct Running {
    app: AppHandle,
    line: Line,
    started: Instant,
}

/// Shows `command` as running in the terminal.
pub fn start(app: &AppHandle, command: impl Into<String>) -> Running {
    let terminal = app.state::<Terminal>();
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let line = Line {
        id: terminal.next.fetch_add(1, Ordering::Relaxed),
        at,
        command: command.into(),
        status: Status::Running,
        detail: None,
        ms: None,
    };
    let running = Running { app: app.clone(), line, started: Instant::now() };
    running.send();
    running
}

/// Runs `f`, shown as `command`, and records whether it worked.
pub fn run<T, E: std::fmt::Display>(app: &AppHandle, command: impl Into<String>, f: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    let running = start(app, command);
    let result = f();
    match &result {
        Ok(_) => running.ok(None),
        Err(e) => running.failed(&e.to_string()),
    }
    result
}

impl Running {
    fn send(&self) {
        self.app.state::<Terminal>().put(self.line.clone());
        let _ = self.app.emit("terminal", &self.line);
    }

    /// Updates what's shown under a running command, e.g. "12,000 files".
    pub fn progress(&mut self, detail: impl Into<String>) {
        self.line.detail = Some(detail.into());
        self.send();
    }

    pub fn ok(mut self, detail: Option<String>) {
        self.finish(Status::Ok, detail);
    }

    pub fn failed(mut self, error: &str) {
        self.finish(Status::Failed, Some(error.to_string()));
    }

    fn finish(&mut self, status: Status, detail: Option<String>) {
        self.line.status = status;
        self.line.detail = detail.or(self.line.detail.take());
        self.line.ms = Some(self.started.elapsed().as_millis() as u64);
        self.send();
    }
}

/// A path as it'd be typed: home as `~`, quoted when it needs to be.
pub fn path(p: &Path, home: &Path) -> String {
    let (prefix, rest) = match p.strip_prefix(home) {
        Ok(r) if r.as_os_str().is_empty() => return "~".into(),
        Ok(r) => ("~/", r.to_string_lossy().into_owned()),
        Err(_) => ("", p.to_string_lossy().into_owned()),
    };
    let plain = rest.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+@:,".contains(c));
    if plain { format!("{prefix}{rest}") } else { format!("{prefix}'{}'", rest.replace('\'', r"'\''")) }
}

/// "12,345"
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_paths_as_typed() {
        let home = Path::new("/Users/me");
        assert_eq!(path(Path::new("/Users/me/Library/Caches/Google"), home), "~/Library/Caches/Google");
        assert_eq!(path(Path::new("/Users/me/Library/Application Support/x"), home), "~/'Library/Application Support/x'");
        assert_eq!(path(Path::new("/Applications/NDI Tools.app"), home), "'/Applications/NDI Tools.app'");
        assert_eq!(path(home, home), "~");
    }

    #[test]
    fn groups_thousands() {
        assert_eq!((count(7), count(1234), count(1_234_567)), ("7".to_string(), "1,234".to_string(), "1,234,567".to_string()));
    }
}
