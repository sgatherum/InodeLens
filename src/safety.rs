//! System path normalization and multi-tier safety guardrails for Delete, Trash, Move, and Symlink operations.

use crate::platform;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SafetyVerdict {
    Safe,
    Caution(String),
    Forbidden(String),
}

impl SafetyVerdict {
    pub fn is_forbidden(&self) -> bool {
        matches!(self, SafetyVerdict::Forbidden(_))
    }

    pub fn is_caution(&self) -> bool {
        matches!(self, SafetyVerdict::Caution(_))
    }
}

/// Normalizes a Unix/Windows path string without touching disk (collapsing `.`, `..`, and duplicate slashes).
/// Uses direct ASCII separator slicing (`'/'` and `'\\'` are single-byte ASCII `< 0x80`, never inside multi-byte UTF-8)
/// for zero intermediate allocations and fast symbolic verification in AWS Kani.
pub fn normalize_path_str(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let rooted = matches!(bytes.first(), Some(b'/' | b'\\'));

    // Fast stack buffer for short paths (<= 16 bytes) avoids heap Vec allocation in both
    // production path checks and AWS Kani symbolic MIR verification.
    let mut stack_parts: [&str; 16] = [""; 16];
    let mut stack_len = 0usize;
    let use_stack = bytes.len() <= 16;
    let mut heap_parts: Vec<&str> = if use_stack {
        Vec::new()
    } else {
        Vec::with_capacity((bytes.len() / 2) + 2)
    };

    let mut seg_start = 0usize;
    let mut i = 0usize;
    while i <= bytes.len() {
        if i == bytes.len() || bytes[i] == b'/' || bytes[i] == b'\\' {
            let seg = &raw[seg_start..i];
            let sb = seg.as_bytes();
            let is_empty = sb.is_empty();
            let is_dot = sb.len() == 1 && sb[0] == b'.';
            let is_dotdot = sb.len() == 2 && sb[0] == b'.' && sb[1] == b'.';
            if is_empty || is_dot {
                // skip empty and `.` segments
            } else if is_dotdot {
                if use_stack {
                    if stack_len > 0 {
                        let lb = stack_parts[stack_len - 1].as_bytes();
                        let last_is_dotdot = lb.len() == 2 && lb[0] == b'.' && lb[1] == b'.';
                        if rooted || !last_is_dotdot {
                            stack_len -= 1;
                        } else {
                            stack_parts[stack_len] = "..";
                            stack_len += 1;
                        }
                    } else if !rooted {
                        stack_parts[stack_len] = "..";
                        stack_len += 1;
                    }
                } else if let Some(&last) = heap_parts.last() {
                    let lb = last.as_bytes();
                    let last_is_dotdot = lb.len() == 2 && lb[0] == b'.' && lb[1] == b'.';
                    if rooted || !last_is_dotdot {
                        heap_parts.pop();
                    } else {
                        heap_parts.push("..");
                    }
                } else if !rooted {
                    heap_parts.push("..");
                }
            } else if use_stack {
                stack_parts[stack_len] = seg;
                stack_len += 1;
            } else {
                heap_parts.push(seg);
            }
            seg_start = i + 1;
        }
        i += 1;
    }

    // Minimum 32-byte allocation keeps capacity > max unwound byte pushes in Kani MIR verification.
    let mut out = String::with_capacity(raw.len().max(32));
    if rooted {
        out.push('/');
    }
    let parts_slice: &[&str] = if use_stack {
        &stack_parts[..stack_len]
    } else {
        &heap_parts
    };
    let mut idx = 0usize;
    while idx < parts_slice.len() {
        if idx > 0 {
            out.push('/');
        }
        let part = parts_slice[idx];
        let pb = part.as_bytes();
        if pb.len() <= 16 && pb.iter().all(|&b| b < 0x80) {
            let mut k = 0usize;
            while k < pb.len() {
                out.push((pb[k] & 0x7F) as char);
                k += 1;
            }
        } else {
            out.push_str(part);
        }
        idx += 1;
    }
    out
}

fn is_equal_or_under(candidate: &str, base: &str) -> bool {
    if base == "/" {
        return candidate.starts_with('/');
    }
    candidate == base
        || (candidate.starts_with(base) && candidate.as_bytes().get(base.len()) == Some(&b'/'))
}

fn is_equal_or_ancestor(candidate: &str, protected: &str) -> bool {
    is_equal_or_under(protected, candidate)
}

pub struct SafetyPolicy {
    forbidden_subtrees: Vec<String>,
    forbidden_exact_or_ancestors: Vec<String>,
    caution_subtrees: Vec<String>,
}

impl SafetyPolicy {
    pub fn system_default() -> Self {
        let home = platform::home_dir().map(|p| normalize_path_str(&p.to_string_lossy()));
        let mut policy = Self::with_home(home.as_deref());
        if let Ok(exe) = std::env::current_exe() {
            let exe_norm = normalize_path_str(&exe.to_string_lossy());
            policy.forbidden_subtrees.push(exe_norm.clone());
            // If running inside a macOS `.app` bundle, protect the running `.app` bundle itself.
            if let Some(app_idx) = exe_norm.find(".app/Contents/MacOS/") {
                policy.forbidden_subtrees.push(exe_norm[..app_idx + 4].to_string());
            }
        }
        policy
    }

    pub fn with_home(home: Option<&str>) -> Self {
        let mut forbidden_subtrees: Vec<String> = [
            "/System",
            "/bin",
            "/sbin",
            "/etc",
            "/boot",
            "/dev",
            "/proc",
            "/sys",
            "/lib",
            "/lib64",
            "/private/etc",
            "/private/var/db",
            "/private/var/vm",
            "/private/var/root",
            "/usr/bin",
            "/usr/sbin",
            "/usr/lib",
            "/usr/libexec",
            "/usr/share",
            "/usr/include",
            "/Library/Apple",
            "/Library/Keychains",
            "/Library/Preferences/SystemConfiguration",
            "/var/db",
            "/var/vm",
        ]
        .into_iter()
        .map(normalize_path_str)
        .collect();

        let mut forbidden_exact_or_ancestors: Vec<String> = [
            "/",
            "/usr",
            "/usr/local",
            "/var",
            "/private",
            "/private/var",
            "/private/tmp",
            "/tmp",
            "/Applications",
            "/Library",
            "/Users",
            "/home",
            "/opt",
            "/Volumes",
            "/mnt",
            "/media",
            "/cores",
            "/nix",
        ]
        .into_iter()
        .map(normalize_path_str)
        .collect();

        let mut caution_subtrees: Vec<String> = [
            "/Applications",
            "/Library",
            "/usr/local",
            "/opt",
            "/var",
            "/private",
            "/nix",
        ]
        .into_iter()
        .map(normalize_path_str)
        .collect();

        if let Some(h) = home.map(normalize_path_str) {
            forbidden_exact_or_ancestors.push(h.clone());
            for top in [
                "Desktop",
                "Documents",
                "Downloads",
                "Library",
                "Movies",
                "Music",
                "Pictures",
                "Applications",
                ".config",
                ".local",
            ] {
                forbidden_exact_or_ancestors.push(normalize_path_str(&format!("{h}/{top}")));
            }
            for secret in [
                ".ssh",
                ".gnupg",
                ".password-store",
                "Library/Keychains",
                "Library/Mobile Documents",
            ] {
                forbidden_subtrees.push(normalize_path_str(&format!("{h}/{secret}")));
            }
            for care in ["Library", ".config", ".local/share"] {
                caution_subtrees.push(normalize_path_str(&format!("{h}/{care}")));
            }
        }

        Self {
            forbidden_subtrees,
            forbidden_exact_or_ancestors,
            caution_subtrees,
        }
    }

    pub fn evaluate(&self, path: &Path) -> SafetyVerdict {
        let p = normalize_path_str(&path.to_string_lossy());
        if p.is_empty() {
            return SafetyVerdict::Forbidden("empty path".into());
        }
        let depth = p.trim_matches('/').split('/').filter(|s| !s.is_empty()).count();
        if depth == 0 {
            return SafetyVerdict::Forbidden("cannot modify filesystem root (/)".into());
        }
        if (p.starts_with("/Volumes/") && depth == 2)
            || (p.starts_with("/mnt/") && depth == 2)
            || (p.starts_with("/media/") && depth <= 3)
        {
            return SafetyVerdict::Forbidden("cannot delete or relocate an entire mounted volume root".into());
        }

        for f in &self.forbidden_subtrees {
            if is_equal_or_under(&p, f) || is_equal_or_ancestor(&p, f) {
                return SafetyVerdict::Forbidden(format!("protected OS/security path ({f})"));
            }
        }

        for exact in &self.forbidden_exact_or_ancestors {
            if is_equal_or_ancestor(&p, exact) {
                return SafetyVerdict::Forbidden(format!("essential root directory ({exact})"));
            }
        }

        for c in &self.caution_subtrees {
            if is_equal_or_under(&p, c) {
                return SafetyVerdict::Caution(format!(
                    "inside {c} — verify no active app depends on this path (or use Move & Leave Symlink)"
                ));
            }
        }

        let base_name = p.rsplit('/').next().unwrap_or("");
        if base_name.starts_with('.') && depth <= 3 {
            return SafetyVerdict::Caution(
                "dotfile/hidden folder — consider Move & Leave Symlink if an app expects this path".into(),
            );
        }

        SafetyVerdict::Safe
    }

    /// Validates that `src` can be relocated into `dest_dir`.
    pub fn validate_move(&self, src: &Path, dest_dir: &Path) -> Result<SafetyVerdict, String> {
        let src_verdict = self.evaluate(src);
        if let SafetyVerdict::Forbidden(reason) = src_verdict {
            return Err(format!("Cannot move {}: {reason}", src.display()));
        }

        let src_norm = normalize_path_str(&src.to_string_lossy());
        let dst_norm = normalize_path_str(&dest_dir.to_string_lossy());
        if dst_norm.is_empty() {
            return Err("Destination folder path is empty".into());
        }
        if is_equal_or_under(&dst_norm, &src_norm) {
            return Err(format!(
                "Cannot move '{}' into itself or one of its subfolders ('{}')",
                src.display(),
                dest_dir.display()
            ));
        }
        for f in &self.forbidden_subtrees {
            if is_equal_or_under(&dst_norm, f) {
                return Err(format!("Destination '{dst_norm}' is inside protected system path '{f}'"));
            }
        }
        if let Some(src_parent) = Path::new(&src_norm).parent() {
            if normalize_path_str(&src_parent.to_string_lossy()) == dst_norm {
                return Err(format!("'{}' is already inside '{}'", src.display(), dest_dir.display()));
            }
        }

        Ok(src_verdict)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safety_blocks_critical_paths_and_allows_user_data() {
        let policy = SafetyPolicy::with_home(Some("/Users/shaun"));
        assert!(policy.evaluate(Path::new("/")).is_forbidden());
        assert!(policy.evaluate(Path::new("/System/Library")).is_forbidden());
        assert!(policy.evaluate(Path::new("/Users/shaun")).is_forbidden());
        assert!(policy.evaluate(Path::new("/Users/shaun/Documents")).is_forbidden());
        assert!(policy.evaluate(Path::new("/Users/shaun/.ssh/id_ed25519")).is_forbidden());
        assert!(policy.evaluate(Path::new("/Volumes/AI Tools")).is_forbidden());

        // Inside Documents or inside external volume is safe!
        assert_eq!(
            policy.evaluate(Path::new("/Users/shaun/Documents/OldArchive.zip")),
            SafetyVerdict::Safe
        );
        assert_eq!(
            policy.evaluate(Path::new("/Volumes/AI Tools/Models/llama3.gguf")),
            SafetyVerdict::Safe
        );

        // Dotfile in home triggers Caution (ideal for Move & Symlink)
        assert!(policy.evaluate(Path::new("/Users/shaun/.ollama")).is_caution());

        // Moving folder into itself is rejected
        assert!(policy
            .validate_move(
                Path::new("/Users/shaun/Project"),
                Path::new("/Users/shaun/Project/subdir")
            )
            .is_err());
    }
}
