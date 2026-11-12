//! Failures: invalid input and source provider errors.

mod support;

use reviewer_structure::{
    SourceError, SourceProvider, StructureError, StructureOptions, build_structure,
};
use support::Fixture;

#[test]
fn duplicate_files_and_blocks_are_rejected() {
    let fixture = Fixture::new().modified("a.py", "x = 1\n", "x = 2\n");
    let mut files = fixture.files.clone();
    files.push(files[0].clone());
    let err =
        build_structure(&files, &fixture.source, None, &StructureOptions::default()).unwrap_err();
    assert!(
        matches!(err, StructureError::DuplicateFile(ref p) if p == "a.py"),
        "{err}"
    );

    let mut files = fixture.files.clone();
    let mut other = files[0].clone();
    other.path = "b.py".into();
    files.push(other);
    let err =
        build_structure(&files, &fixture.source, None, &StructureOptions::default()).unwrap_err();
    assert!(matches!(err, StructureError::DuplicateBlock(_)), "{err}");
}

struct Failing {
    list: bool,
}

impl SourceProvider for Failing {
    fn list_paths(&self) -> Result<Vec<String>, SourceError> {
        if self.list {
            Err("git ls-tree failed".into())
        } else {
            Ok(vec!["lib/util.py".into()])
        }
    }

    fn read_file(&self, _path: &str) -> Result<Option<String>, SourceError> {
        Err("blob read failed".into())
    }
}

#[test]
fn source_provider_errors_are_reported() {
    let fixture = Fixture::new().modified(
        "app.py",
        "from lib.util import helper\n\n\ndef run():\n    return helper()\n",
        "from lib.util import helper\n\n\ndef run():\n    return helper() + 1\n",
    );
    let options = StructureOptions::default();
    let err = build_structure(&fixture.files, &Failing { list: true }, None, &options).unwrap_err();
    assert!(matches!(err, StructureError::ListPaths(_)), "{err}");
    // Resolving `helper` needs the unchanged `lib/util.py`.
    let err =
        build_structure(&fixture.files, &Failing { list: false }, None, &options).unwrap_err();
    assert!(
        matches!(err, StructureError::ReadFile { ref path, .. } if path == "lib/util.py"),
        "{err}"
    );
}

#[test]
fn an_invalid_test_glob_is_an_error() {
    let fixture = Fixture::new().modified("a.py", "x = 1\n", "x = 2\n");
    let options = StructureOptions {
        test_globs: vec!["tests/[a".into()],
        ..Default::default()
    };
    let err = build_structure(&fixture.files, &fixture.source, None, &options).unwrap_err();
    assert!(
        matches!(err, StructureError::InvalidGlob { ref glob, .. } if glob == "tests/[a"),
        "{err}"
    );
}
