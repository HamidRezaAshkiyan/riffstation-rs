//! Safe temporary output file for exports (MCP and CLI adapters).
//!
//! The export is rendered to a temporary file next to the target and renamed into place.
//! The temp name is random (not derived from the process id or a counter), the file is
//! created exclusively (`create_new`, so an existing file or symlink at that name makes
//! creation fail instead of being followed; on Unix `O_NOFOLLOW` is also set), and before
//! the rename the path is checked to still be a regular file and not a symlink. The file is
//! removed on drop unless it was persisted, so errors and panics leave nothing behind.
//!
//! Residual risk: the renderer reopens the temp path by name, so a process that can write
//! to the workspace and guess the random name within that window could still swap it. The
//! pre-rename check catches a swapped-in symlink but cannot undo a write already made.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

pub struct TempFile {
    path: PathBuf,
    armed: bool,
}

/// Creates `path` exclusively, never following a symlink at that name.
pub fn create_exclusive(path: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW);
    }
    o.open(path)
}

fn random_name() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut h = RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        h.write_u128(d.as_nanos());
    }
    format!(".riffstation-export-{:016x}.tmp", h.finish())
}

impl TempFile {
    /// Creates an empty, uniquely named temp file inside `parent`.
    pub fn create_in(parent: &Path) -> io::Result<Self> {
        let mut last = io::Error::new(io::ErrorKind::AlreadyExists, "no free temp name");
        for _ in 0..16 {
            let path = parent.join(random_name());
            match create_exclusive(&path) {
                Ok(_) => return Ok(Self { path, armed: true }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = e,
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Renames the temp file onto `dest`. Refuses (and removes the temp file) if the temp path
    /// is no longer a regular file, for example because a symlink was swapped in.
    pub fn persist(mut self, dest: &Path) -> io::Result<()> {
        let meta = std::fs::symlink_metadata(&self.path)?;
        if !meta.file_type().is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "temporary file is not a regular file"));
        }
        std::fs::rename(&self.path, dest)?;
        self.armed = false;
        Ok(())
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}
