use super::*;

#[test]
fn rejects_non_directory_roots_and_keeps_siblings_for_unsupported_single_files()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("photo.png");
    let note = dir.path().join("note.txt");
    std::fs::write(&photo, b"")?;
    std::fs::write(&note, b"text")?;

    let missing = dir.path().join("missing");
    assert!(matches!(
        scan_directory(&missing),
        Err(StateError::InvalidDirectory(_))
    ));
    assert!(matches!(
        scan_directory_recursive(&missing),
        Err(StateError::InvalidDirectory(_))
    ));
    assert!(matches!(
        scan_path_detailed(&missing),
        Err(StateError::InvalidDirectory(_))
    ));
    assert!(matches!(
        scan_directory(&photo),
        Err(StateError::InvalidDirectory(_))
    ));

    let from_note = scan_path_detailed(&note)?;
    assert_eq!(from_note.entries.len(), 1);
    assert_eq!(from_note.entries[0].file_name, "photo.png");
    assert_eq!(from_note.initial_index, 0);
    assert_eq!(from_note.skipped_extensions, vec![".txt".to_string()]);

    let from_photo = scan_path_detailed(&photo)?;
    assert_eq!(from_photo.entries.len(), 1);
    assert_eq!(from_photo.initial_index, 0);
    let (entries, index) = scan_path(&photo)?;
    assert_eq!(entries.len(), 1);
    assert_eq!(index, 0);

    let empty_dir = dir.path().join("empty");
    std::fs::create_dir(&empty_dir)?;
    assert!(scan_directory(&empty_dir)?.is_empty());
    let empty = scan_directory_recursive(&empty_dir)?;
    assert!(empty.entries.is_empty());
    assert_eq!(empty.initial_index, 0);
    assert!(empty.skipped_extensions.is_empty());
    Ok(())
}

#[test]
fn recursive_scan_honors_depth_limit_and_caps_unknown_extensions()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let mut nested = root.path().to_path_buf();
    for level in 1..=7 {
        nested.push(format!("d{level}"));
    }
    let deepest_kept = root
        .path()
        .join("d1")
        .join("d2")
        .join("d3")
        .join("d4")
        .join("d5")
        .join("d6");
    std::fs::create_dir_all(deepest_kept.join("d7"))?;
    std::fs::write(deepest_kept.join("kept.png"), b"")?;
    std::fs::write(nested.join("too_deep.png"), b"")?;
    for ext in ["abcx", "abc", "def", "ghi", "jkl", "mno", "pqr"] {
        std::fs::write(root.path().join(format!("unknown.{ext}")), b"")?;
    }
    std::fs::write(root.path().join("metadata.json"), b"{}")?;
    std::fs::write(root.path().join("preview.xmp"), b"<x/>")?;

    let outcome = scan_path_detailed(root.path())?;
    assert_eq!(outcome.entries.len(), 1);
    assert_eq!(outcome.entries[0].file_name, "kept.png");
    assert_eq!(outcome.initial_index, 0);
    assert_eq!(outcome.skipped_extensions.len(), 6);
    let allowed = [".abc", ".def", ".ghi", ".abcx", ".jkl", ".mno", ".pqr"];
    for extension in &outcome.skipped_extensions {
        assert!(allowed.contains(&extension.as_str()), "{extension}");
        assert_ne!(extension, ".json");
        assert_ne!(extension, ".xmp");
    }
    Ok(())
}

#[test]
fn large_directory_enforces_entry_cap_and_cancellation() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    // Create 100 subfolders x 101 files = 10,100 entries (> MAX_SCAN_ENTRIES = 10,000).
    for folder_idx in 0..100 {
        let sub = root.path().join(format!("batch_{folder_idx:03}"));
        std::fs::create_dir(&sub)?;
        for file_idx in 0..101 {
            std::fs::File::create(sub.join(format!("img_{file_idx:03}.jpg")))?;
        }
    }

    let outcome = scan_directory_recursive(root.path())?;
    assert_eq!(outcome.entries.len(), scanner::MAX_SCAN_ENTRIES);
    assert!(
        outcome
            .entries
            .windows(2)
            .all(|pair| pair[0].path < pair[1].path),
        "large scan output must remain deterministically sorted"
    );

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(scan_cancellable(root.path(), &cancelled).is_none());
    Ok(())
}
