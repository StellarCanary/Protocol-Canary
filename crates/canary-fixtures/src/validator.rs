//! Validating a loaded set of fixtures.
//!
//! A broken fixture is reported as [`FixtureError`], never silently turned
//! into a project incompatibility: bad fixture data is a problem with the
//! fixture pack, not evidence about the project under test.

use std::collections::HashMap;

use canary_core::FixtureStore;

use crate::digest::MAX_FILE_BYTES;
use crate::loader::FixtureError;
use crate::manifest::LoadedFixture;

/// Validates `fixtures` and, if valid, builds a [`FixtureStore`] from their
/// metadata.
pub fn validate(fixtures: &[LoadedFixture]) -> Result<FixtureStore, FixtureError> {
    check_unique_ids(fixtures)?;
    check_referenced_files_exist(fixtures)?;

    Ok(FixtureStore::new(
        fixtures.iter().map(|f| f.metadata.clone()).collect(),
    ))
}

fn check_unique_ids(fixtures: &[LoadedFixture]) -> Result<(), FixtureError> {
    let mut seen = HashMap::new();
    for fixture in fixtures {
        if let Some(first) = seen.insert(fixture.metadata.id.clone(), &fixture.source_path) {
            return Err(FixtureError::DuplicateId {
                id: fixture.metadata.id.clone(),
                first: first.clone(),
                second: fixture.source_path.clone(),
            });
        }
    }
    Ok(())
}

fn check_referenced_files_exist(fixtures: &[LoadedFixture]) -> Result<(), FixtureError> {
    for fixture in fixtures {
        for (kind, reference) in [
            ("input", &fixture.input_file),
            ("expected", &fixture.expected_file),
        ] {
            let Some(path) = reference else { continue };
            // `symlink_metadata` does not follow links, so a link in place of
            // a payload is reported as such instead of being read through.
            match std::fs::symlink_metadata(path) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(FixtureError::SymbolicLink { path: path.clone() });
                }
                Ok(meta) if meta.file_type().is_file() => {
                    let size = meta.len();
                    if size > MAX_FILE_BYTES {
                        return Err(FixtureError::ReferencedFileTooLarge {
                            id: fixture.metadata.id.clone(),
                            source_path: fixture.source_path.clone(),
                            kind,
                            referenced: path.clone(),
                            size,
                            limit: MAX_FILE_BYTES,
                        });
                    }
                }
                _ => {
                    return Err(FixtureError::MissingReferencedFile {
                        id: fixture.metadata.id.clone(),
                        source_path: fixture.source_path.clone(),
                        kind,
                        referenced: path.clone(),
                    });
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use canary_core::{ProtocolVersion, Surface};
    use std::path::PathBuf;

    fn fixture(id: &str, source_path: &str) -> LoadedFixture {
        LoadedFixture {
            metadata: canary_core::FixtureMetadata {
                id: id.to_string(),
                protocol: ProtocolVersion(28),
                surface: Surface::Xdr,
                category: "test".into(),
                description: "test".into(),
                source_reference: None,
                required_capabilities: vec![],
                content_digest: String::new(),
            },
            source_path: PathBuf::from(source_path),
            input_file: None,
            expected_file: None,
            body: toml::Value::Table(Default::default()),
            verification: None,
        }
    }

    #[test]
    fn accepts_unique_fixtures_with_no_missing_files() {
        let fixtures = vec![fixture("a", "a.toml"), fixture("b", "b.toml")];
        let store = validate(&fixtures).expect("valid");
        assert_eq!(store.len(), 2);
    }

    #[test]
    fn rejects_duplicate_ids() {
        let fixtures = vec![fixture("dup", "a.toml"), fixture("dup", "b.toml")];
        let err = validate(&fixtures).unwrap_err();
        assert!(matches!(err, FixtureError::DuplicateId { .. }));
    }

    #[test]
    fn rejects_missing_referenced_input_file() {
        let dir = crate::test_support::temp_dir("validator-missing-file");
        let mut f = fixture("a", "a.toml");
        f.input_file = Some(dir.path.join("does-not-exist.bin"));
        let err = validate(&[f]).unwrap_err();
        assert!(matches!(err, FixtureError::MissingReferencedFile { .. }));
    }

    #[test]
    fn accepts_an_existing_referenced_input_file() {
        let dir = crate::test_support::temp_dir("validator-existing-file");
        let file_path = dir.path.join("input.bin");
        std::fs::write(&file_path, b"data").unwrap();
        let mut f = fixture("a", "a.toml");
        f.input_file = Some(file_path);
        assert!(validate(&[f]).is_ok());
    }

    /// Creates `link` pointing at `target`. Returns `false` when the platform
    /// refuses (Windows without the symlink privilege), so the caller can skip
    /// instead of failing for a reason unrelated to the validator.
    fn try_symlink(target: &std::path::Path, link: &std::path::Path) -> bool {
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
    fn rejects_symbolic_link_referenced_payload() {
        let dir = crate::test_support::temp_dir("validator-symlink-input");
        let target = dir.path.join("target.bin");
        std::fs::write(&target, b"data").unwrap();
        let link = dir.path.join("link.bin");
        if !try_symlink(&target, &link) {
            eprintln!("skipping: this platform cannot create symbolic links");
            return;
        }
        let mut f = fixture("a", "a.toml");
        f.input_file = Some(link.clone());

        let err = validate(&[f]).unwrap_err();

        match err {
            FixtureError::SymbolicLink { path } => assert_eq!(path, link),
            other => panic!("expected SymbolicLink naming the link, got: {other:?}"),
        }
    }

    #[test]
    fn rejects_symbolic_link_referenced_expected_payload() {
        let dir = crate::test_support::temp_dir("validator-symlink-expected");
        let target = dir.path.join("target.bin");
        std::fs::write(&target, b"data").unwrap();
        let link = dir.path.join("link.bin");
        if !try_symlink(&target, &link) {
            eprintln!("skipping: this platform cannot create symbolic links");
            return;
        }
        let mut f = fixture("a", "a.toml");
        f.expected_file = Some(link.clone());

        let err = validate(&[f]).unwrap_err();

        match err {
            FixtureError::SymbolicLink { path } => assert_eq!(path, link),
            other => panic!("expected SymbolicLink naming the link, got: {other:?}"),
        }
    }

    #[test]
    fn a_dangling_symbolic_link_is_reported_as_a_link_not_a_missing_file() {
        let dir = crate::test_support::temp_dir("validator-symlink-dangling");
        let link = dir.path.join("dangling.bin");
        if !try_symlink(&dir.path.join("never-created.bin"), &link) {
            eprintln!("skipping: this platform cannot create symbolic links");
            return;
        }
        let mut f = fixture("a", "a.toml");
        f.input_file = Some(link.clone());

        let err = validate(&[f]).unwrap_err();

        assert!(
            matches!(&err, FixtureError::SymbolicLink { path } if *path == link),
            "expected SymbolicLink for a dangling link, got: {err:?}"
        );
    }

    #[test]
    fn rejects_oversized_referenced_input_and_expected_files() {
        let dir = crate::test_support::temp_dir("validator-oversized-file");
        let oversized = dir.path.join("big.bin");
        std::fs::write(&oversized, vec![0u8; MAX_FILE_BYTES as usize + 1]).unwrap();

        for (kind, use_input) in [("input", true), ("expected", false)] {
            let mut f = fixture("a", "a.toml");
            if use_input {
                f.input_file = Some(oversized.clone());
            } else {
                f.expected_file = Some(oversized.clone());
            }
            let err = validate(&[f]).unwrap_err();
            match &err {
                FixtureError::ReferencedFileTooLarge {
                    kind: reported_kind,
                    size,
                    limit,
                    ..
                } => {
                    assert_eq!(*reported_kind, kind);
                    assert_eq!(*size, MAX_FILE_BYTES + 1);
                    assert_eq!(*limit, MAX_FILE_BYTES);
                }
                other => panic!("expected ReferencedFileTooLarge, got: {other:?}"),
            }
            assert!(err.to_string().contains("over the"), "{err}");
        }
    }

    #[test]
    fn rejects_missing_referenced_expected_file() {
        let dir = crate::test_support::temp_dir("validator-missing-expected-file");
        let mut f = fixture("a", "a.toml");
        f.input_file = None;
        f.expected_file = Some(dir.path.join("does-not-exist.bin"));
        let err = validate(&[f]).unwrap_err();
        assert!(
            matches!(
                err,
                FixtureError::MissingReferencedFile {
                    kind: "expected",
                    ..
                }
            ),
            "expected MissingReferencedFile with kind \"expected\", got: {err:?}"
        );
    }
}
