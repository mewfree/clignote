use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, TryRecvError};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineStatus {
    #[default]
    Unchanged,
    Added,
    Modified,
}

/// The directory containing `path`, `.` for a bare file name.
fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// Fetch the committed (HEAD) content of `path` from git.
/// Returns `None` if the file is not tracked, the repo doesn't exist, etc.
pub fn get_head_lines(path: &Path) -> Option<Vec<String>> {
    // `HEAD:./filename` resolves the path relative to the current working
    // directory inside the repo, which is what we want.
    let file_name = path.file_name()?;
    let show_arg = format!("HEAD:./{}", file_name.to_string_lossy());

    let output = Command::new("git")
        .arg("show")
        .arg(&show_arg)
        .current_dir(parent_dir(path))
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let text = std::str::from_utf8(&output.stdout).ok()?;
    Some(text.lines().map(str::to_owned).collect())
}

/// Diff the `new` buffer lines against `head` (committed) lines.
///
/// Returns one `LineStatus` per line in `new`:
/// - `Added`    — line did not exist in HEAD (pure insertion)
/// - `Modified` — line is part of a hunk that replaced old content
/// - `Unchanged` — line is identical in HEAD
///
/// If `head` is `None` the file is new; every line is `Added`.
pub fn diff_with_head(head: Option<&[String]>, new: &[String]) -> Vec<LineStatus> {
    let Some(old) = head else {
        return vec![LineStatus::Added; new.len()];
    };

    let m = old.len();
    let n = new.len();
    let mut result = vec![LineStatus::Unchanged; n];

    if m == 0 {
        result.fill(LineStatus::Added);
        return result;
    }
    if n == 0 {
        return result;
    }

    // Strip common prefix / suffix to shrink the LCS problem.
    let prefix = old
        .iter()
        .zip(new.iter())
        .take_while(|(a, b)| a == b)
        .count();
    if prefix == m && prefix == n {
        return result; // identical
    }
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();

    let old_mid = &old[prefix..m - suffix];
    let new_mid = &new[prefix..n - suffix];

    if old_mid.is_empty() {
        // Pure insertion — no old lines to replace.
        result[prefix..n - suffix].fill(LineStatus::Added);
        return result;
    }
    if new_mid.is_empty() {
        return result; // Pure deletion — nothing to mark.
    }

    let mm = old_mid.len();
    let mn = new_mid.len();

    // Guard against pathological cases: fall back to all-Modified when the
    // matrix would be too large (> ~250 k entries).
    if mm * mn > 250_000 {
        result[prefix..n - suffix].fill(LineStatus::Modified);
        return result;
    }

    // Build LCS DP table (working backwards) as one flat, row-major buffer.
    let stride = mn + 1;
    let mut dp = vec![0u16; (mm + 1) * stride];
    for i in (0..mm).rev() {
        for j in (0..mn).rev() {
            dp[i * stride + j] = if old_mid[i] == new_mid[j] {
                dp[(i + 1) * stride + j + 1].saturating_add(1)
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + j + 1])
            };
        }
    }

    // Walk the edit script, grouping consecutive changes into hunks.
    let mut i = 0usize;
    let mut j = 0usize;

    while i < mm || j < mn {
        if i < mm && j < mn && old_mid[i] == new_mid[j] {
            i += 1;
            j += 1;
            continue;
        }

        // Start of a change hunk — consume until the next equal line.
        let hunk_j_start = j;
        let mut has_delete = false;
        let mut has_insert = false;

        while i < mm || j < mn {
            if i < mm && j < mn && old_mid[i] == new_mid[j] {
                break; // back to equal
            }
            if i < mm && (j >= mn || dp[(i + 1) * stride + j] >= dp[i * stride + j + 1]) {
                has_delete = true;
                i += 1;
            } else if j < mn {
                has_insert = true;
                j += 1;
            }
        }

        if has_insert {
            let status = if has_delete {
                LineStatus::Modified
            } else {
                LineStatus::Added
            };
            let lo = prefix + hunk_j_start;
            let hi = prefix + j;
            result[lo..hi].fill(status);
        }
    }

    result
}

// ── Commit and push ───────────────────────────────────────────────────────────

/// A commit-and-push running on a worker thread.
pub struct CommitJob {
    rx: mpsc::Receiver<Result<String, String>>,
    started: Instant,
    saved: String,
    msg: String,
    pub path: PathBuf,
}

impl CommitJob {
    /// Commit and push `path` in the background. `saved` is the status message
    /// of the save that preceded it.
    pub fn start(path: PathBuf, msg: String, saved: String) -> Self {
        let (tx, rx) = mpsc::channel();
        let (job_path, job_msg) = (path.clone(), msg.clone());
        std::thread::spawn(move || {
            let _ = tx.send(git_commit_push(&job_path, &job_msg));
        });
        Self {
            rx,
            started: Instant::now(),
            saved,
            msg,
            path,
        }
    }

    /// The status message to show once the job has finished.
    pub fn poll(&self) -> Option<String> {
        let result = match self.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("git job died".to_string()),
        };
        Some(match result {
            Ok(out) => format!("{}; {out} ({})", self.saved, self.msg),
            Err(e) => format!("{}; git: {e}", self.saved),
        })
    }

    /// A spinner frame plus elapsed seconds, e.g. `⠹ committing and pushing… 3s`.
    pub fn spinner_line(&self) -> String {
        const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let elapsed = self.started.elapsed();
        let frame = (elapsed.as_millis() / 100) as usize % FRAMES.len();
        format!(
            "{} committing and pushing… {}s",
            FRAMES[frame],
            elapsed.as_secs()
        )
    }
}

/// Run `git` in `dir`, returning trimmed stdout or a stderr-based error.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = if err.trim().is_empty() {
            String::from_utf8_lossy(&out.stdout)
        } else {
            err
        };
        Err(err.trim().lines().next().unwrap_or("failed").to_string())
    }
}

/// Stage and commit `path` (skipped when unchanged), then push.
fn git_commit_push(path: &Path, message: &str) -> Result<String, String> {
    let dir = parent_dir(path);
    let file = path
        .file_name()
        .and_then(|f| f.to_str())
        .ok_or("invalid file name")?;
    git(dir, &["add", "--", file])?;
    let committed = git(dir, &["diff", "--cached", "--quiet", "--", file]).is_err();
    if committed {
        git(dir, &["commit", "-m", message, "--", file])?;
    }
    git(dir, &["push"]).or_else(|_| git(dir, &["push", "origin", "HEAD"]))?;
    Ok(if committed {
        "committed and pushed".into()
    } else {
        "nothing to commit, pushed".into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One mark per line of `new`: `+` added, `~` modified, `.` unchanged.
    fn marks(old: &str, new: &str) -> String {
        let lines = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
        diff_with_head(Some(&lines(old)), &lines(new))
            .into_iter()
            .map(|s| match s {
                LineStatus::Added => '+',
                LineStatus::Modified => '~',
                LineStatus::Unchanged => '.',
            })
            .collect()
    }

    #[test]
    fn classifies_changed_lines() {
        assert_eq!(marks("a b c", "a b c"), "...");
        assert_eq!(marks("a b c", "a x b c"), ".+..");
        assert_eq!(marks("a b c", "a x c"), ".~.");
        assert_eq!(marks("a b c", "a c"), "..");
        assert_eq!(marks("a b c d", "x a c y d"), "+..+.");
    }

    #[test]
    fn untracked_file_is_all_added() {
        let new = vec!["a".to_string(), "b".to_string()];
        assert_eq!(diff_with_head(None, &new), vec![LineStatus::Added; 2]);
    }
}
