//! Git repository and worktree HEAD discovery and resolution.

use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Errors that can occur when discovering or resolving a Git repository or worktree.
#[derive(Debug, thiserror::Error)]
pub enum GitDiscoveryError {
    /// No `.git` file or directory was found at the given location.
    #[error("git repository not found at '{0}'")]
    NotFound(PathBuf),

    /// The `.git` file is corrupted or not a valid worktree pointer.
    #[error("corrupted .git worktree pointer file at '{path}': {reason}")]
    CorruptPointerFile { path: PathBuf, reason: String },

    /// The `.git` pointer file references a `gitdir` path that does not exist.
    #[error("dangling .git worktree pointer at '{pointer}' pointing to nonexistent '{target}'")]
    DanglingPointer { pointer: PathBuf, target: PathBuf },

    /// The HEAD file or the referenced branch could not be resolved.
    #[error("invalid or unresolvable HEAD reference: {0}")]
    InvalidReference(String),

    /// A `.git` or `HEAD` path is a symbolic link and is not followed.
    #[error("symbolic link not allowed at '{path}'")]
    SymlinkNotAllowed { path: PathBuf },

    /// An I/O error occurred during discovery.
    #[error("I/O error during git discovery: {0}")]
    Io(#[from] std::io::Error),
}

/// Information about a resolved Git `HEAD`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadInfo {
    /// The full 40-character (or 64-character) commit SHA.
    pub commit: String,
    /// The branch name, or `None` if HEAD is detached.
    pub branch: Option<String>,
}

impl HeadInfo {
    /// Creates a new [`HeadInfo`].
    pub fn new(commit: impl Into<String>, branch: Option<impl Into<String>>) -> Self {
        Self {
            commit: commit.into(),
            branch: branch.map(Into::into),
        }
    }

    /// The commit hash.
    pub fn commit(&self) -> &str {
        &self.commit
    }

    /// The branch name, or `None` if detached.
    pub fn branch(&self) -> Option<&str> {
        self.branch.as_deref()
    }

    /// Returns `true` if HEAD is detached.
    pub fn is_detached(&self) -> bool {
        self.branch.is_none()
    }
}

impl From<HeadInfo> for canary_core::GitContext {
    fn from(info: HeadInfo) -> Self {
        canary_core::GitContext {
            commit: Some(info.commit),
            branch: info.branch,
            is_dirty: None,
        }
    }
}

fn is_valid_commit_sha(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn is_absolute_gitdir_path(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    raw.starts_with('/')
        || raw.starts_with('\\')
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

fn resolve_ref_sha(
    gitdir: &Path,
    common_dir: &Path,
    ref_path: &str,
) -> Result<Option<String>, GitDiscoveryError> {
    const MAX_REF_DEPTH: usize = 8;
    let mut current = ref_path.to_string();
    let mut seen = HashSet::new();

    for _ in 0..MAX_REF_DEPTH {
        if !seen.insert(current.clone()) {
            return Err(GitDiscoveryError::InvalidReference(format!(
                "symbolic ref cycle detected while resolving '{ref_path}'"
            )));
        }

        let loose_in_gitdir = gitdir.join(&current);
        if let Ok(content) = fs::read_to_string(&loose_in_gitdir) {
            let trimmed = content.trim();
            if is_valid_commit_sha(trimmed) {
                return Ok(Some(trimmed.to_string()));
            }
            if let Some(next) = trimmed.strip_prefix("ref:") {
                let next = next.trim();
                if next.is_empty() {
                    return Err(GitDiscoveryError::InvalidReference(format!(
                        "empty symbolic ref target in '{}'",
                        loose_in_gitdir.display()
                    )));
                }
                current = next.to_string();
                continue;
            }
        }

        let loose_in_common = common_dir.join(&current);
        if let Ok(content) = fs::read_to_string(&loose_in_common) {
            let trimmed = content.trim();
            if is_valid_commit_sha(trimmed) {
                return Ok(Some(trimmed.to_string()));
            }
            if let Some(next) = trimmed.strip_prefix("ref:") {
                let next = next.trim();
                if next.is_empty() {
                    return Err(GitDiscoveryError::InvalidReference(format!(
                        "empty symbolic ref target in '{}'",
                        loose_in_common.display()
                    )));
                }
                current = next.to_string();
                continue;
            }
        }

        let packed_refs = common_dir.join("packed-refs");
        if let Ok(file) = fs::File::open(&packed_refs) {
            for line in BufReader::new(file).lines() {
                let Ok(line) = line else {
                    break;
                };
                let line = line.trim();
                if line.starts_with('#') || line.starts_with('^') || line.is_empty() {
                    continue;
                }
                let mut parts = line.split_whitespace();
                if let (Some(sha), Some(name)) = (parts.next(), parts.next()) {
                    if name == current && is_valid_commit_sha(sha) {
                        return Ok(Some(sha.to_string()));
                    }
                }
            }
        }

        return Ok(None);
    }

    Err(GitDiscoveryError::InvalidReference(format!(
        "symbolic ref depth exceeded while resolving '{ref_path}'"
    )))
}

fn run_git_rev_parse(worktree_root: &Path) -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(worktree_root)
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    if is_valid_commit_sha(trimmed) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// Resolves the HEAD commit hash and branch name for a repository or linked worktree.
///
/// # Worktree Support
///
/// If `path` contains a `.git` file (a linked Git worktree), this function
/// parses the `gitdir: <path>` pointer, handles relative or absolute paths,
/// validates that the target gitdir exists, and resolves the worktree's HEAD.
///
/// If the `.git` pointer file is malformed or points to a nonexistent directory,
/// returns [`GitDiscoveryError`] without panicking.
pub fn resolve_head(path: impl AsRef<Path>) -> Result<HeadInfo, GitDiscoveryError> {
    let path_ref = path.as_ref();
    let (worktree_root, git_path) =
        if path_ref.is_file() || path_ref.file_name() == Some(std::ffi::OsStr::new(".git")) {
            (
                path_ref.parent().unwrap_or(path_ref).to_path_buf(),
                path_ref.to_path_buf(),
            )
        } else {
            (path_ref.to_path_buf(), path_ref.join(".git"))
        };

    let git_meta = match fs::symlink_metadata(&git_path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(GitDiscoveryError::NotFound(git_path));
        }
        Err(error) => return Err(GitDiscoveryError::Io(error)),
    };
    if git_meta.file_type().is_symlink() {
        return Err(GitDiscoveryError::SymlinkNotAllowed { path: git_path });
    }

    let (resolved_gitdir, common_dir) = if git_meta.is_file() {
        let bytes = fs::read(&git_path)?;
        let content =
            String::from_utf8(bytes).map_err(|_| GitDiscoveryError::CorruptPointerFile {
                path: git_path.clone(),
                reason: "pointer file is not valid UTF-8".to_string(),
            })?;

        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Err(GitDiscoveryError::CorruptPointerFile {
                path: git_path.clone(),
                reason: "pointer file is empty".to_string(),
            });
        }

        let raw_target = if let Some(rest) = trimmed.strip_prefix("gitdir:") {
            rest.trim()
        } else {
            return Err(GitDiscoveryError::CorruptPointerFile {
                path: git_path.clone(),
                reason: "missing 'gitdir:' prefix".to_string(),
            });
        };

        if raw_target.is_empty() {
            return Err(GitDiscoveryError::CorruptPointerFile {
                path: git_path.clone(),
                reason: "empty gitdir path in pointer file".to_string(),
            });
        }

        let target_path = PathBuf::from(raw_target);
        let resolved = if is_absolute_gitdir_path(raw_target) {
            target_path
        } else {
            worktree_root.join(&target_path)
        };

        if !resolved.is_dir() {
            return Err(GitDiscoveryError::DanglingPointer {
                pointer: git_path.clone(),
                target: resolved,
            });
        }

        let commondir_file = resolved.join("commondir");
        let common = if commondir_file.is_file() {
            let cd_content = fs::read_to_string(&commondir_file)?;
            let cd_trimmed = cd_content.trim();
            if cd_trimmed.is_empty() {
                return Err(GitDiscoveryError::CorruptPointerFile {
                    path: commondir_file.clone(),
                    reason: "commondir file is empty".to_string(),
                });
            }
            let cd_path = PathBuf::from(cd_trimmed);
            if is_absolute_gitdir_path(cd_trimmed) {
                cd_path
            } else {
                resolved.join(&cd_path)
            }
        } else {
            resolved.clone()
        };

        (resolved, common)
    } else if git_meta.is_dir() {
        (git_path.clone(), git_path)
    } else {
        return Err(GitDiscoveryError::NotFound(git_path));
    };

    let head_file = resolved_gitdir.join("HEAD");
    let head_meta = match fs::symlink_metadata(&head_file) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(GitDiscoveryError::InvalidReference(format!(
                "HEAD file not found at '{}'",
                head_file.display()
            )));
        }
        Err(error) => return Err(GitDiscoveryError::Io(error)),
    };
    if head_meta.file_type().is_symlink() {
        return Err(GitDiscoveryError::SymlinkNotAllowed { path: head_file });
    }
    if !head_meta.is_file() {
        return Err(GitDiscoveryError::InvalidReference(format!(
            "HEAD path is not a regular file at '{}'",
            head_file.display()
        )));
    }

    let head_content = fs::read_to_string(&head_file)?;
    let head_trimmed = head_content.trim();

    if let Some(ref_target) = head_trimmed.strip_prefix("ref:") {
        let ref_path = ref_target.trim();
        let branch_name = if let Some(name) = ref_path.strip_prefix("refs/heads/") {
            name.to_string()
        } else {
            ref_path.to_string()
        };

        let commit_sha = resolve_ref_sha(&resolved_gitdir, &common_dir, ref_path)?
            .or_else(|| run_git_rev_parse(&worktree_root));

        match commit_sha {
            Some(sha) => Ok(HeadInfo {
                commit: sha,
                branch: Some(branch_name),
            }),
            None => Err(GitDiscoveryError::InvalidReference(format!(
                "could not resolve commit for ref '{ref_path}'"
            ))),
        }
    } else if is_valid_commit_sha(head_trimmed) {
        Ok(HeadInfo {
            commit: head_trimmed.to_string(),
            branch: None,
        })
    } else {
        Err(GitDiscoveryError::InvalidReference(format!(
            "malformed HEAD contents: '{head_trimmed}'"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(prefix: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "canary-git-discovery-{prefix}-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).expect("failed to create scratch directory");
            Scratch(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn init_gitdir(root: &Path) -> PathBuf {
        let git_dir = root.join(".git");
        std::fs::create_dir_all(git_dir.join("refs/heads")).unwrap();
        git_dir
    }

    fn try_symlink_dir(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_dir(target, link).is_ok()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (target, link);
            false
        }
    }

    fn try_symlink_file(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(target, link).is_ok()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (target, link);
            false
        }
    }

    #[test]
    fn resolve_head_reports_unborn_branch() {
        let scratch = Scratch::new("unborn");
        let git_dir = init_gitdir(scratch.path());
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let err = resolve_head(scratch.path()).unwrap_err();
        match err {
            GitDiscoveryError::InvalidReference(msg) => {
                assert!(msg.contains("refs/heads/main"), "{msg}");
            }
            other => panic!("expected InvalidReference, got {other:?}"),
        }
    }

    #[test]
    fn resolve_head_supports_nested_branch_names() {
        let scratch = Scratch::new("nested");
        let git_dir = init_gitdir(scratch.path());
        std::fs::create_dir_all(git_dir.join("refs/heads/feat/sub")).unwrap();
        let sha = "0123456789abcdef0123456789abcdef01234567";
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/feat/sub/topic\n").unwrap();
        std::fs::write(
            git_dir.join("refs/heads/feat/sub/topic"),
            format!("{sha}\n"),
        )
        .unwrap();

        let head = resolve_head(scratch.path()).expect("nested branch should resolve");
        assert_eq!(head.commit(), sha);
        assert_eq!(head.branch(), Some("feat/sub/topic"));
        assert!(!head.is_detached());
    }

    #[test]
    fn resolve_head_supports_non_branch_symbolic_refs() {
        let scratch = Scratch::new("tag-ref");
        let git_dir = init_gitdir(scratch.path());
        std::fs::create_dir_all(git_dir.join("refs/tags")).unwrap();
        let sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        std::fs::write(git_dir.join("HEAD"), "ref: refs/tags/v1.0\n").unwrap();
        std::fs::write(git_dir.join("refs/tags/v1.0"), format!("{sha}\n")).unwrap();

        let head = resolve_head(scratch.path()).expect("tag ref should resolve");
        assert_eq!(head.commit(), sha);
        assert_eq!(head.branch(), Some("refs/tags/v1.0"));
    }

    #[test]
    fn head_info_helpers_and_context_conversion_work() {
        let head = HeadInfo::new("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", Some("main"));
        assert_eq!(head.commit(), "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        assert_eq!(head.branch(), Some("main"));
        assert!(!head.is_detached());

        let ctx: canary_core::GitContext = head.clone().into();
        assert_eq!(ctx.commit.as_deref(), Some(head.commit()));
        assert_eq!(ctx.branch.as_deref(), head.branch());
        assert_eq!(ctx.is_dirty, None);

        let detached = HeadInfo::new("cccccccccccccccccccccccccccccccccccccccc", None::<String>);
        assert!(detached.is_detached());
        assert_eq!(detached.branch(), None);
    }

    #[test]
    fn resolve_ref_sha_follows_chained_symbolic_refs() {
        let scratch = Scratch::new("chain");
        let git_dir = init_gitdir(scratch.path());
        let sha = "dddddddddddddddddddddddddddddddddddddddd";
        std::fs::write(git_dir.join("refs/heads/alias"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(git_dir.join("refs/heads/main"), format!("{sha}\n")).unwrap();

        let resolved = resolve_ref_sha(&git_dir, &git_dir, "refs/heads/alias").unwrap();
        assert_eq!(resolved.as_deref(), Some(sha));
    }

    #[test]
    fn resolve_ref_sha_detects_symbolic_ref_cycles() {
        let scratch = Scratch::new("cycle");
        let git_dir = init_gitdir(scratch.path());
        std::fs::write(git_dir.join("refs/heads/a"), "ref: refs/heads/b\n").unwrap();
        std::fs::write(git_dir.join("refs/heads/b"), "ref: refs/heads/a\n").unwrap();

        let err = resolve_ref_sha(&git_dir, &git_dir, "refs/heads/a").unwrap_err();
        match err {
            GitDiscoveryError::InvalidReference(msg) => assert!(msg.contains("cycle"), "{msg}"),
            other => panic!("expected InvalidReference, got {other:?}"),
        }
    }

    #[test]
    fn resolve_head_rejects_empty_commondir_file() {
        let scratch = Scratch::new("empty-commondir");
        let worktree_root = scratch.path().join("wt");
        let gitdir = scratch.path().join("actual-gitdir");
        std::fs::create_dir_all(&worktree_root).unwrap();
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(
            worktree_root.join(".git"),
            format!("gitdir: {}\n", gitdir.display()),
        )
        .unwrap();
        std::fs::write(gitdir.join("commondir"), "\n").unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let err = resolve_head(&worktree_root).unwrap_err();
        match err {
            GitDiscoveryError::CorruptPointerFile { path, reason } => {
                assert!(path.ends_with("commondir"));
                assert!(reason.contains("empty"), "{reason}");
            }
            other => panic!("expected CorruptPointerFile, got {other:?}"),
        }
    }

    #[test]
    fn resolve_head_treats_windows_drive_gitdir_as_absolute() {
        let scratch = Scratch::new("win-drive");
        let worktree_root = scratch.path().join("wt");
        std::fs::create_dir_all(&worktree_root).unwrap();
        std::fs::write(worktree_root.join(".git"), "gitdir: C:\\repo\\.git\n").unwrap();

        let err = resolve_head(&worktree_root).unwrap_err();
        match err {
            GitDiscoveryError::DanglingPointer { target, .. } => {
                assert_eq!(target, PathBuf::from("C:\\repo\\.git"));
            }
            other => panic!("expected DanglingPointer, got {other:?}"),
        }
    }

    #[test]
    fn resolve_head_rejects_symlinked_git_path() {
        let scratch = Scratch::new("symlink-git");
        let repo = scratch.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let outside = scratch.path().join("outside-gitdir");
        std::fs::create_dir_all(&outside).unwrap();
        let sha = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
        std::fs::write(outside.join("HEAD"), format!("{sha}\n")).unwrap();

        if !try_symlink_dir(&outside, &repo.join(".git")) {
            eprintln!("skipping: this platform cannot create directory symbolic links");
            return;
        }

        let err = resolve_head(&repo).unwrap_err();
        match err {
            GitDiscoveryError::SymlinkNotAllowed { path } => {
                assert!(path.ends_with(".git"), "{}", path.display());
            }
            other => panic!("expected SymlinkNotAllowed, got {other:?}"),
        }
    }

    #[test]
    fn resolve_head_rejects_dangling_symlinked_git_path() {
        let scratch = Scratch::new("dangling-symlink-git");
        let repo = scratch.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let missing = scratch.path().join("missing-gitdir");

        if !try_symlink_dir(&missing, &repo.join(".git")) {
            eprintln!("skipping: this platform cannot create directory symbolic links");
            return;
        }

        let err = resolve_head(&repo).unwrap_err();
        match err {
            GitDiscoveryError::SymlinkNotAllowed { path } => {
                assert!(path.ends_with(".git"), "{}", path.display());
            }
            other => panic!("expected SymlinkNotAllowed, got {other:?}"),
        }
    }

    #[test]
    fn resolve_head_rejects_symlinked_head_file() {
        let scratch = Scratch::new("symlink-head");
        let repo = scratch.path().join("repo");
        let git_dir = init_gitdir(&repo);
        let outside = scratch.path().join("outside-head");
        let sha = "ffffffffffffffffffffffffffffffffffffffff";
        std::fs::write(&outside, format!("{sha}\n")).unwrap();

        if !try_symlink_file(&outside, &git_dir.join("HEAD")) {
            eprintln!("skipping: this platform cannot create file symbolic links");
            return;
        }

        let err = resolve_head(&repo).unwrap_err();
        match err {
            GitDiscoveryError::SymlinkNotAllowed { path } => {
                assert!(path.ends_with("HEAD"), "{}", path.display());
            }
            other => panic!("expected SymlinkNotAllowed, got {other:?}"),
        }
    }

    #[test]
    fn resolve_head_rejects_dangling_symlinked_head_file() {
        let scratch = Scratch::new("dangling-symlink-head");
        let repo = scratch.path().join("repo");
        let git_dir = init_gitdir(&repo);
        let missing = scratch.path().join("missing-head");

        if !try_symlink_file(&missing, &git_dir.join("HEAD")) {
            eprintln!("skipping: this platform cannot create file symbolic links");
            return;
        }

        let err = resolve_head(&repo).unwrap_err();
        match err {
            GitDiscoveryError::SymlinkNotAllowed { path } => {
                assert!(path.ends_with("HEAD"), "{}", path.display());
            }
            other => panic!("expected SymlinkNotAllowed, got {other:?}"),
        }
    }

    #[test]
    fn resolve_ref_sha_reads_packed_refs() {
        let scratch = Scratch::new("packed-refs");
        let git_dir = init_gitdir(scratch.path());
        let sha = "1111111111111111111111111111111111111111";
        std::fs::write(
            git_dir.join("packed-refs"),
            format!("# pack-refs with: peeled fully-peeled sorted\n{sha} refs/heads/main\n"),
        )
        .unwrap();

        let resolved = resolve_ref_sha(&git_dir, &git_dir, "refs/heads/main").unwrap();
        assert_eq!(resolved.as_deref(), Some(sha));
    }

    #[test]
    fn resolve_ref_sha_ignores_comments_and_peeled_lines_in_packed_refs() {
        let scratch = Scratch::new("packed-refs-peeled");
        let git_dir = init_gitdir(scratch.path());
        let main_sha = "2222222222222222222222222222222222222222";
        let tag_sha = "3333333333333333333333333333333333333333";
        let peeled_sha = "4444444444444444444444444444444444444444";
        std::fs::write(
            git_dir.join("packed-refs"),
            format!(
                "# pack-refs with: peeled fully-peeled sorted\n\
                 # a comment referencing refs/heads/commented\n\
                 {main_sha} refs/heads/main\n\
                 {tag_sha} refs/tags/v1.0\n\
                 ^{peeled_sha}\n"
            ),
        )
        .unwrap();

        assert_eq!(
            resolve_ref_sha(&git_dir, &git_dir, "refs/heads/main")
                .unwrap()
                .as_deref(),
            Some(main_sha)
        );
        assert_eq!(
            resolve_ref_sha(&git_dir, &git_dir, "refs/tags/v1.0")
                .unwrap()
                .as_deref(),
            Some(tag_sha)
        );
        assert_eq!(
            resolve_ref_sha(&git_dir, &git_dir, "refs/heads/commented").unwrap(),
            None
        );
    }

    #[test]
    fn resolve_ref_sha_prefers_loose_refs_over_packed_refs() {
        let scratch = Scratch::new("loose-precedence");
        let git_dir = init_gitdir(scratch.path());
        let packed_sha = "5555555555555555555555555555555555555555";
        let loose_sha = "6666666666666666666666666666666666666666";
        std::fs::write(
            git_dir.join("packed-refs"),
            format!("{packed_sha} refs/heads/main\n"),
        )
        .unwrap();
        std::fs::write(git_dir.join("refs/heads/main"), format!("{loose_sha}\n")).unwrap();

        let resolved = resolve_ref_sha(&git_dir, &git_dir, "refs/heads/main").unwrap();
        assert_eq!(resolved.as_deref(), Some(loose_sha));
    }
}
