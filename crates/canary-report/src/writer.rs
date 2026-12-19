//! Atomic file writes for rendered reports.
//!
//! `--output` must never leave a truncated or partially written report on
//! disk: a consumer (or the next run) reading the file after a crash would
//! see unparseable JSON. Writing to a sibling temporary file and renaming
//! it into place makes the replacement atomic — the destination always
//! holds either the old bytes or the new ones, never a mixture.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Sequence number that, together with the process id, keeps sibling
/// temporary file names unique across concurrent writes in this process.
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Writes `content` to `path` atomically and returns only once the new
/// bytes are in place.
///
/// The content is written to a uniquely named temporary file in `path`'s
/// own directory, flushed to disk, and then renamed over `path`. Because
/// the rename happens on the same filesystem it is atomic: a reader at any
/// moment sees either the complete previous report or the complete new one
/// — a crash, `SIGKILL` or a full disk can no longer leave a truncated file
/// at `path`.
///
/// Guarantees:
///
/// - **Concurrent writes do not collide.** The temporary file name includes
///   the process id and an atomic sequence number, so two writers targeting
///   the same output path never share a temporary file.
/// - **Permissions are preserved.** When `path` already exists, its
///   permissions are copied onto the replacement before the rename, so
///   overwriting a report never widens or drops the file's mode.
/// - **No orphans.** If any step fails, the temporary file is removed
///   again before the error is returned; a failed write leaves the
///   directory as it was.
/// - **Actionable errors.** The returned error names `path`, so a caller
///   (the CLI's `--output`) can point at the unusable destination.
///
/// # Examples
///
/// ```no_run
/// use std::path::Path;
/// canary_report::atomic_write_report(Path::new("report.json"), "{}\n")?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn atomic_write_report(path: &Path, content: &str) -> io::Result<()> {
    atomic_write_report_with(path, |file| file.write_all(content.as_bytes()))
}

/// Writes to `path` atomically using a streaming write callback.
///
/// The callback receives the open sibling temporary file and can write the
/// report directly to it without first building the whole report in memory.
/// The file is synced and renamed into place only when the callback returns
/// `Ok`; on any failure the temporary file is removed.
pub fn atomic_write_report_with(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let temp = temp_path(path)?;
    if let Err(err) = write_via_temp(&temp, path, write) {
        // Best effort: never leave a partial temporary file behind, whatever
        // went wrong (unwritable directory, full disk, ...).
        let _ = fs::remove_file(&temp);
        return Err(io::Error::new(
            err.kind(),
            format!("failed to write report to {}: {err}", path.display()),
        ));
    }
    Ok(())
}

/// The sibling temporary file used for `path`: the same directory, the same
/// file name plus a unique `.tmp.<pid>.<seq>` suffix — same directory so the
/// final rename stays on one filesystem and is atomic.
fn temp_path(path: &Path) -> io::Result<PathBuf> {
    if path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} names no report file", path.display()),
        ));
    }
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut temp = path.as_os_str().to_os_string();
    temp.push(format!(".tmp.{}.{}", std::process::id(), sequence));
    Ok(PathBuf::from(temp))
}

fn write_via_temp(
    temp: &Path,
    destination: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let mut file = fs::File::create(temp)?;
    write(&mut file)?;
    // Flush before the rename so the destination never names data that is
    // still only in this process's buffers.
    file.sync_all()?;
    drop(file);

    // Carry an existing report's permissions onto the replacement. Skipped
    // for a first write, which gets the default permissions a plain create
    // would have produced.
    if let Ok(metadata) = fs::metadata(destination) {
        fs::set_permissions(temp, metadata.permissions())?;
    }

    fs::rename(temp, destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[test]
    fn a_path_without_a_file_name_is_rejected_before_any_write() {
        let err = atomic_write_report(Path::new("no-file-name/.."), "x").unwrap_err();
        assert!(
            err.to_string().contains("names no report file"),
            "actionable message, got: {err}"
        );
    }

    #[test]
    fn the_temp_file_is_a_unique_sibling_in_the_same_directory() {
        let temp = temp_path(Path::new("out/report.json")).unwrap();
        assert_eq!(temp.parent(), Some(Path::new("out")));
        let name = temp.file_name().unwrap().to_string_lossy();
        assert!(
            name.starts_with(&format!("report.json.tmp.{}.", std::process::id())),
            "unexpected temporary name: {name}"
        );
        let other = temp_path(Path::new("out/report.json")).unwrap();
        assert_ne!(temp, other, "each call must get its own temporary file");
    }

    #[test]
    fn concurrent_writes_use_distinct_temp_files_and_leave_complete_output() {
        let dir = std::env::temp_dir().join(format!(
            "canary-report-writer-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("report.json");

        let writer_count = 8;
        let barrier = Arc::new(Barrier::new(writer_count));
        let contents: Vec<String> = (0..writer_count)
            .map(|i| format!("{{\"writer\":{i},\"payload\":\"{}\"}}\n", "x".repeat(4096)))
            .collect();

        let mut handles = Vec::new();
        for content in contents.clone() {
            let path = path.clone();
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                atomic_write_report(&path, &content).unwrap();
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }

        let final_content = fs::read_to_string(&path).unwrap();
        assert!(
            contents.contains(&final_content),
            "the destination must hold one complete write"
        );
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(
            leftovers.is_empty(),
            "no temporary files may remain: {leftovers:?}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
