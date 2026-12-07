use riffstation_core::error::ServiceError;
use riffstation_core::workspace::Workspace;
use std::fs;

fn setup() -> (tempfile::TempDir, Workspace) {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::new(tmp.path().join("ws"), vec![]).unwrap();
    (tmp, ws)
}

fn denied<T: std::fmt::Debug>(r: Result<T, ServiceError>) -> bool {
    matches!(r, Err(ServiceError::PathNotAllowed(_)))
}

#[test]
fn rejects_dotdot_escape() {
    let (tmp, ws) = setup();
    fs::write(tmp.path().join("secret.txt"), "x").unwrap();
    assert!(denied(ws.resolve_read("../secret.txt")));
    assert!(denied(ws.resolve_write("../secret.txt")));
    assert!(denied(ws.resolve_write("sub/../../secret.txt")));
    assert!(denied(ws.resolve_read("sub/../ok.wav")));
}

#[test]
fn rejects_absolute_outside() {
    let (tmp, ws) = setup();
    let outside = tmp.path().join("outside.wav");
    fs::write(&outside, "x").unwrap();
    assert!(denied(ws.resolve_read(outside.to_str().unwrap())));
    assert!(denied(ws.resolve_write(outside.to_str().unwrap())));
    assert!(denied(ws.resolve_read("/etc/passwd")));
}

#[cfg(unix)]
#[test]
fn rejects_symlink_escape() {
    let (tmp, ws) = setup();
    let outside = tmp.path().join("outside.txt");
    fs::write(&outside, "x").unwrap();
    let root = tmp.path().join("ws");
    std::os::unix::fs::symlink(&outside, root.join("link.txt")).unwrap();
    assert!(denied(ws.resolve_read("link.txt")));
    assert!(denied(ws.resolve_write("link.txt")));
    // dangling symlink pointing outside: writing would create the target outside
    std::os::unix::fs::symlink(tmp.path().join("nonexistent.txt"), root.join("dangling.txt")).unwrap();
    assert!(denied(ws.resolve_write("dangling.txt")));
    assert!(denied(ws.resolve_read("dangling.txt")));
}

#[cfg(unix)]
#[test]
fn symlinked_parent_dir_write_is_rejected() {
    let (tmp, ws) = setup();
    let outside_dir = tmp.path().join("outdir");
    fs::create_dir(&outside_dir).unwrap();
    std::os::unix::fs::symlink(&outside_dir, tmp.path().join("ws").join("dirlink")).unwrap();
    assert!(denied(ws.resolve_write("dirlink/new.wav")));
    assert!(denied(ws.resolve_write("dirlink/deeper/new.wav")));
    assert!(!outside_dir.join("deeper").exists(), "must not create dirs outside the root");
}

#[test]
fn allows_inside_and_creates_subfolder_for_write() {
    let (tmp, ws) = setup();
    let p = ws.resolve_write("stems/song/out.wav").unwrap();
    let root = fs::canonicalize(tmp.path().join("ws")).unwrap();
    assert!(p.starts_with(&root));
    assert!(p.parent().unwrap().is_dir());
    assert!(!p.exists(), "resolve_write must not create the file");
    assert!(ws.resolve_read("stems/song/out.wav").unwrap().starts_with(&root));
}

#[test]
fn rejected_write_creates_nothing() {
    let (tmp, ws) = setup();
    assert!(denied(ws.resolve_write("a/../../evil/x.wav")));
    assert!(!tmp.path().join("evil").exists());
    assert!(!tmp.path().join("ws").join("a").exists());
}

#[test]
fn read_allows_allowlisted_dir_but_write_does_not() {
    let tmp = tempfile::tempdir().unwrap();
    let music = tmp.path().join("music");
    fs::create_dir(&music).unwrap();
    fs::write(music.join("a.wav"), "x").unwrap();
    let ws = Workspace::new(tmp.path().join("ws"), vec![music.clone()]).unwrap();
    let abs = music.join("a.wav");
    assert!(ws.resolve_read(abs.to_str().unwrap()).is_ok());
    assert!(denied(ws.resolve_write(abs.to_str().unwrap())));
    assert!(denied(ws.resolve_write(music.join("new.wav").to_str().unwrap())));
}

#[test]
fn rejects_odd_names() {
    let (_tmp, ws) = setup();
    assert!(denied(ws.resolve_read("")));
    assert!(denied(ws.resolve_write("")));
    assert!(denied(ws.resolve_read("a\0b.wav")));
    assert!(denied(ws.resolve_write("a\0b.wav")));
}

#[test]
fn existing_file_write_is_allowed_and_reported() {
    let (tmp, ws) = setup();
    let f = tmp.path().join("ws").join("exists.wav");
    fs::write(&f, "x").unwrap();
    let p = ws.resolve_write("exists.wav").unwrap();
    assert!(p.exists(), "caller can detect overwrite from the returned path");
    assert_eq!(p, fs::canonicalize(&f).unwrap());
}

#[test]
fn sibling_prefix_dir_is_not_inside_root() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::new(tmp.path().join("ws"), vec![]).unwrap();
    let evil = tmp.path().join("ws-evil");
    fs::create_dir(&evil).unwrap();
    fs::write(evil.join("f.wav"), "x").unwrap();
    assert!(denied(ws.resolve_read(evil.join("f.wav").to_str().unwrap())));
    assert!(denied(ws.resolve_write(evil.join("f.wav").to_str().unwrap())));
    assert!(denied(ws.resolve_write("../ws-evil/f.wav")));
}

#[test]
fn reserved_data_dir_is_off_limits_for_read_and_write() {
    let (_tmp, ws) = setup();
    fs::create_dir_all(ws.root().join(riffstation_core::workspace::RESERVED_DATA_DIR)).unwrap();
    for p in [".riffstation-data/btc_model.onnx", "./.riffstation-data/btc_model.onnx", ".riffstation-data"] {
        assert!(denied(ws.resolve_read(p)), "read {p}");
        assert!(denied(ws.resolve_write(p)), "write {p}");
    }
    let abs = ws.root().join(".riffstation-data").join("models").join("m.onnx");
    assert!(denied(ws.resolve_read(abs.to_str().unwrap())));
    assert!(denied(ws.resolve_write(abs.to_str().unwrap())));
    // Rejected even before the folder exists on disk.
    let (_t2, ws2) = setup();
    assert!(denied(ws2.resolve_write(".riffstation-data/x")));
}

#[cfg(unix)]
#[test]
fn symlink_into_reserved_data_dir_is_rejected() {
    let (_tmp, ws) = setup();
    let data = ws.root().join(".riffstation-data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("btc_model.onnx"), "x").unwrap();
    std::os::unix::fs::symlink(&data, ws.root().join("link")).unwrap();
    assert!(denied(ws.resolve_read("link/btc_model.onnx")));
    assert!(denied(ws.resolve_write("link/btc_model.onnx")));
    assert!(denied(ws.resolve_write("link/new.bin")));
}

#[cfg(target_os = "macos")]
#[test]
fn case_variant_of_reserved_data_dir_is_rejected_on_macos() {
    let (_tmp, ws) = setup();
    fs::create_dir_all(ws.root().join(".riffstation-data")).unwrap();
    assert!(denied(ws.resolve_read(".RIFFSTATION-DATA/x")));
    assert!(denied(ws.resolve_write(".Riffstation-Data/x")));
}

#[test]
fn similarly_named_sibling_is_not_reserved() {
    let (_tmp, ws) = setup();
    assert!(ws.resolve_write(".riffstation-data-x/a.wav").is_ok());
    assert!(ws.resolve_read(".riffstation-datax/a.wav").is_ok());
}

#[test]
fn allow_listed_dir_may_contain_a_folder_with_the_reserved_name() {
    let tmp = tempfile::tempdir().unwrap();
    let allow = tmp.path().join("music");
    fs::create_dir_all(allow.join(".riffstation-data")).unwrap();
    fs::write(allow.join(".riffstation-data/song.wav"), "x").unwrap();
    let ws = Workspace::new(tmp.path().join("ws"), vec![allow.clone()]).unwrap();
    assert!(ws.resolve_read(allow.join(".riffstation-data/song.wav").to_str().unwrap()).is_ok());
}

#[test]
fn case_variants_of_reserved_dir_are_rejected_whether_or_not_it_exists() {
    // Folder does not exist yet.
    let (_t, ws) = setup();
    for p in [".RiffStation-Data/x", ".RIFFSTATION-DATA/btc_model.onnx", ".riffstation-data/x"] {
        assert!(denied(ws.resolve_write(p)), "write {p} (absent)");
        assert!(denied(ws.resolve_read(p)), "read {p} (absent)");
    }
    assert!(!ws.root().join(".RiffStation-Data").exists(), "rejected write must create nothing");
    // Folder exists.
    let (_t2, ws2) = setup();
    fs::create_dir_all(ws2.root().join(".riffstation-data")).unwrap();
    for p in [".RiffStation-Data/x", ".RIFFSTATION-DATA/btc_model.onnx"] {
        assert!(denied(ws2.resolve_write(p)), "write {p} (present)");
        assert!(denied(ws2.resolve_read(p)), "read {p} (present)");
    }
    assert!(ws2.resolve_write(".riffstation-data-x/a.wav").is_ok());
    assert!(ws2.resolve_read(".Riffstation-Data-X/a.wav").is_ok());
}

#[test]
fn nested_folder_with_reserved_name_is_allowed() {
    let (_t, ws) = setup();
    assert!(ws.resolve_write("sub/.riffstation-data/x").is_ok());
    assert!(ws.resolve_read("sub/.riffstation-data/x").is_ok());
}

#[test]
fn allow_dir_that_is_parent_of_root_cannot_read_reserved_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::new(tmp.path().join("ws"), vec![tmp.path().to_path_buf()]).unwrap();
    fs::create_dir_all(ws.root().join(".riffstation-data")).unwrap();
    fs::write(ws.root().join(".riffstation-data/x"), "x").unwrap();
    assert!(denied(ws.resolve_read(".riffstation-data/x")));
    let abs = tmp.path().join("ws/.riffstation-data/x");
    assert!(denied(ws.resolve_read(abs.to_str().unwrap())));
    // The parent itself is still readable.
    fs::write(tmp.path().join("song.wav"), "x").unwrap();
    assert!(ws.resolve_read(tmp.path().join("song.wav").to_str().unwrap()).is_ok());
}
