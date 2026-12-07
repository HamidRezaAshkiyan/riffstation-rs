//! File sandbox for agent-supplied paths (MCP and CLI adapters).
//!
//! Every path an agent supplies passes through `resolve_read` or `resolve_write`.
//! Reads may touch the workspace root and any allow-listed directory. Writes may
//! only touch the workspace root.
//!
//! Method: reject empty, NUL and any `..` component outright, join relative
//! paths onto the root, canonicalise the deepest existing ancestor (this follows
//! every symlink on the existing part), re-append the not-yet-existing tail
//! (plain names only, so it cannot climb out), then check the result with
//! `Path::starts_with` against the canonical roots. A symlink that exists but
//! cannot be resolved (dangling) is rejected. Roots are canonicalised once at
//! construction. Between resolving and using a path another process could swap a
//! component for a symlink (TOCTOU); callers should open the returned path
//! promptly.

use crate::error::ServiceError;
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Folder inside the workspace root that holds app state (models, sessions). Agents may not read or write it.
pub const RESERVED_DATA_DIR: &str = ".riffstation-data";

#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
    allow_read: Vec<PathBuf>,
}

impl Workspace {
    /// Creates `root` if missing. Allow-listed read dirs that do not exist (or
    /// cannot be canonicalised) are skipped silently, so a stale entry in
    /// `RIFFSTATION_ALLOW_DIRS` never grants access to anything.
    pub fn new(root: PathBuf, allow_read_dirs: Vec<PathBuf>) -> io::Result<Self> {
        std::fs::create_dir_all(&root)?;
        let root = std::fs::canonicalize(&root)?;
        let allow_read = allow_read_dirs
            .iter()
            .filter_map(|d| std::fs::canonicalize(d).ok())
            .collect();
        Ok(Self { root, allow_read })
    }

    /// Reads `RIFFSTATION_WORKSPACE` (default `~/riffstation-workspace`) and
    /// `RIFFSTATION_ALLOW_DIRS` (platform path-list separated, empty segments ignored).
    pub fn from_env() -> io::Result<Self> {
        Self::from_env_with_root(None)
    }

    /// Like `from_env`, but a given `root` (for example a `--workspace` flag) replaces
    /// `RIFFSTATION_WORKSPACE`. `RIFFSTATION_ALLOW_DIRS` still applies.
    pub fn from_env_with_root(root: Option<PathBuf>) -> io::Result<Self> {
        let root = match root.or_else(|| std::env::var_os("RIFFSTATION_WORKSPACE").filter(|v| !v.is_empty()).map(PathBuf::from)) {
            Some(v) => v,
            None => {
                let home = std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .or_else(|| {
                        #[cfg(windows)]
                        {
                            std::env::var_os("USERPROFILE").filter(|v| !v.is_empty())
                        }
                        #[cfg(not(windows))]
                        {
                            None
                        }
                    })
                    .ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::NotFound,
                            "HOME is not set; set RIFFSTATION_WORKSPACE",
                        )
                    })?;
                PathBuf::from(home).join("riffstation-workspace")
            }
        };
        let allow = std::env::var_os("RIFFSTATION_ALLOW_DIRS")
            .map(|v| {
                std::env::split_paths(&v)
                    .filter(|p| !p.as_os_str().is_empty())
                    .collect()
            })
            .unwrap_or_default();
        Self::new(root, allow)
    }

    /// Creates (if missing) and returns `<root>/.riffstation-data`, the reserved data folder.
    /// Creates the real folder first so it always exists with canonical casing; refuses if a
    /// differently-cased folder already occupies that name (case-insensitive volumes) or if the
    /// folder is a symbolic link. Messages never contain an absolute path.
    pub fn prepare_data_dir(&self) -> Result<PathBuf, String> {
        let data_dir = self.root.join(RESERVED_DATA_DIR);
        if let Ok(entries) = std::fs::read_dir(&self.root) {
            for e in entries.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n != RESERVED_DATA_DIR && n.to_lowercase() == RESERVED_DATA_DIR.to_lowercase() {
                    return Err(format!(
                        "workspace contains '{n}', which collides with {RESERVED_DATA_DIR}; rename or remove it"
                    ));
                }
            }
        }
        if std::fs::symlink_metadata(&data_dir).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
            return Err(format!("{RESERVED_DATA_DIR} in the workspace is a symbolic link; refusing to start (remove it)"));
        }
        std::fs::create_dir_all(&data_dir).map_err(|e| format!("cannot create {RESERVED_DATA_DIR}: {e}"))?;
        Ok(data_dir)
    }

    /// The canonical workspace root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves a path for reading: inside the workspace or an allow-listed dir.
    pub fn resolve_read(&self, p: &str) -> Result<PathBuf, ServiceError> {
        let resolved = self.resolve(p)?;
        self.reject_reserved(p, &resolved)?;
        if resolved.starts_with(&self.root) || self.allow_read.iter().any(|d| resolved.starts_with(d)) {
            Ok(resolved)
        } else {
            Err(outside(p))
        }
    }

    /// Resolves a path for writing: inside the workspace only. Creates missing
    /// parent directories (after validation); never creates the file itself.
    /// An existing file resolves normally; the caller reports the overwrite.
    pub fn resolve_write(&self, p: &str) -> Result<PathBuf, ServiceError> {
        let resolved = self.resolve(p)?;
        self.reject_reserved(p, &resolved)?;
        if !resolved.starts_with(&self.root) {
            return Err(outside(p));
        }
        if let Some(parent) = resolved.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ServiceError::Io(format!("Could not create folder for {p}: {e}")))?;
        }
        Ok(resolved)
    }

    /// Rejects the workspace root's reserved data folder. Only the first component
    /// under the canonical root is examined, compared case-insensitively (Unicode
    /// `to_lowercase`) whether or not the folder exists yet, because default macOS
    /// volumes are case-insensitive and such a path would become the live data dir.
    /// `.riffstation-data-x` is a different name and stays allowed.
    fn reject_reserved(&self, p: &str, resolved: &Path) -> Result<(), ServiceError> {
        let first = resolved
            .strip_prefix(&self.root)
            .ok()
            .and_then(|rel| rel.components().next());
        if let Some(Component::Normal(name)) = first {
            if name.to_string_lossy().to_lowercase() == RESERVED_DATA_DIR.to_lowercase() {
                return Err(ServiceError::PathNotAllowed(format!(
                    "{p} is inside {RESERVED_DATA_DIR}, a reserved folder that agents cannot read or write"
                )));
            }
        }
        Ok(())
    }

    fn resolve(&self, p: &str) -> Result<PathBuf, ServiceError> {
        if p.is_empty() {
            return Err(ServiceError::PathNotAllowed("empty path".into()));
        }
        if p.contains('\0') {
            return Err(ServiceError::PathNotAllowed(format!("{p:?} contains a NUL byte")));
        }
        let path = Path::new(p);
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(ServiceError::PathNotAllowed(format!(
                "{p} contains '..'; use a path inside the workspace without '..'"
            )));
        }
        let full = if path.is_absolute() { path.to_path_buf() } else { self.root.join(path) };

        // Walk up to the deepest ancestor that canonicalises, collecting the tail.
        let mut tail: Vec<OsString> = Vec::new();
        let mut cur = full.as_path();
        let mut base = loop {
            match std::fs::canonicalize(cur) {
                Ok(c) => break c,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if std::fs::symlink_metadata(cur).is_ok() {
                        return Err(ServiceError::PathNotAllowed(format!(
                            "{p} is a broken symbolic link"
                        )));
                    }
                    match (cur.parent(), cur.file_name()) {
                        (Some(parent), Some(name)) => {
                            tail.push(name.to_os_string());
                            cur = parent;
                        }
                        _ => return Err(outside(p)),
                    }
                }
                Err(_) => {
                    return Err(ServiceError::PathNotAllowed(format!("{p} is not a usable path")))
                }
            }
        };
        for name in tail.into_iter().rev() {
            base.push(name);
        }
        Ok(base)
    }
}

fn outside(p: &str) -> ServiceError {
    ServiceError::PathNotAllowed(format!("{p} is outside the workspace and its allowed folders"))
}
