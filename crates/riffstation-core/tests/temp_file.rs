use riffstation_core::temp_file::{create_exclusive, TempFile};
use std::fs;

#[test]
fn names_are_random_and_files_are_created_exclusively() {
    let d = tempfile::tempdir().unwrap();
    let a = TempFile::create_in(d.path()).unwrap();
    let b = TempFile::create_in(d.path()).unwrap();
    assert_ne!(a.path(), b.path());
    assert!(a.path().is_file() && b.path().is_file());
    let name = a.path().file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with(".riffstation-export-") && name.ends_with(".tmp"));
    // 16 hex digits of randomness, not a pid or counter.
    assert_eq!(name.len(), ".riffstation-export-".len() + 16 + ".tmp".len());
}

#[cfg(unix)]
#[test]
fn planted_symlink_at_a_guessed_name_is_not_followed() {
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("victim.txt");
    fs::write(&victim, "keep me").unwrap();
    // Existing target and dangling target: both must be refused, never written through.
    let link1 = d.path().join("guess1.tmp");
    std::os::unix::fs::symlink(&victim, &link1).unwrap();
    let link2 = d.path().join("guess2.tmp");
    std::os::unix::fs::symlink(outside.path().join("new.txt"), &link2).unwrap();
    assert!(create_exclusive(&link1).is_err());
    assert!(create_exclusive(&link2).is_err());
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep me");
    assert!(!outside.path().join("new.txt").exists());
}

#[cfg(unix)]
#[test]
fn persist_refuses_a_swapped_in_symlink_and_cleans_up() {
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("victim.txt");
    fs::write(&victim, "keep me").unwrap();
    let t = TempFile::create_in(d.path()).unwrap();
    let p = t.path().to_path_buf();
    fs::remove_file(&p).unwrap();
    std::os::unix::fs::symlink(&victim, &p).unwrap();
    let dest = d.path().join("out.wav");
    assert!(t.persist(&dest).is_err());
    assert!(!dest.exists(), "symlink must not be renamed into place");
    assert!(fs::symlink_metadata(&p).is_err(), "temp path removed on failure");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep me");
}

#[test]
fn persist_renames_and_drop_cleans_up() {
    let d = tempfile::tempdir().unwrap();
    let t = TempFile::create_in(d.path()).unwrap();
    let p = t.path().to_path_buf();
    fs::write(&p, "x").unwrap();
    let dest = d.path().join("out.wav");
    t.persist(&dest).unwrap();
    assert!(dest.is_file() && !p.exists());
    let t2 = TempFile::create_in(d.path()).unwrap();
    let p2 = t2.path().to_path_buf();
    drop(t2);
    assert!(!p2.exists());
}
