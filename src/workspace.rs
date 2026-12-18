//! Workspace management for ephemeral services
//!
//! Each workspace (directory with a .eph file) gets a unique ID based on
//! its absolute path. This ensures multiple checkouts of the same project
//! don't conflict with each other.

use crate::parser::{self, EphFile, Layer};
use crate::platform::HostPlatform;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The workspace's base configuration file. Its presence is what makes a
/// directory a workspace.
pub const EPH_FILE: &str = ".eph";

/// The optional per-checkout override merged over [`EPH_FILE`]. It never makes
/// a directory a workspace on its own.
pub const LOCAL_EPH_FILE: &str = ".eph.local";

pub(crate) const WORKSPACE_METADATA_FILE: &str = "workspace.json";
const WORKSPACE_METADATA_SCHEMA: u32 = 1;
const RESOURCE_ID_LEN: usize = 16;
const LEGACY_RESOURCE_ID_LEN: usize = 8;

/// Cross-workspace state that lets `eph system prune` decide whether a state
/// directory still points at a real workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WorkspaceMetadata {
    pub(crate) schema: u32,
    pub(crate) workspace_id: String,
    pub(crate) short_id: String,
    pub(crate) workspace_path: PathBuf,
    pub(crate) container_prefix: String,
    pub(crate) last_seen_unix_secs: u64,
}

impl WorkspaceMetadata {
    pub(crate) fn for_workspace(workspace: &Workspace) -> Self {
        WorkspaceMetadata {
            schema: WORKSPACE_METADATA_SCHEMA,
            workspace_id: workspace.id.clone(),
            short_id: workspace.short_id.clone(),
            workspace_path: workspace.path.clone(),
            container_prefix: workspace.container_prefix(),
            last_seen_unix_secs: current_unix_secs(),
        }
    }

    pub(crate) async fn load_from_state_dir(state_dir: &Path) -> Result<Self> {
        let path = state_dir.join(WORKSPACE_METADATA_FILE);
        let contents = tokio::fs::read_to_string(&path)
            .await
            .with_context(|| format!("failed to read workspace metadata: {}", path.display()))?;
        Self::parse(&contents)
            .with_context(|| format!("failed to parse workspace metadata: {}", path.display()))
    }

    /// Blocking twin of [`Self::load_from_state_dir`] for callers that are
    /// already doing synchronous directory walks (prune's classification).
    pub(crate) fn load_from_state_dir_sync(state_dir: &Path) -> Result<Self> {
        let path = state_dir.join(WORKSPACE_METADATA_FILE);
        let contents = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read workspace metadata: {}", path.display()))?;
        Self::parse(&contents)
            .with_context(|| format!("failed to parse workspace metadata: {}", path.display()))
    }

    fn parse(contents: &str) -> Result<Self> {
        let metadata: Self = serde_json::from_str(contents)?;
        if metadata.schema != WORKSPACE_METADATA_SCHEMA {
            anyhow::bail!("unsupported workspace metadata schema {}", metadata.schema);
        }
        if !metadata.workspace_path.is_absolute() {
            anyhow::bail!(
                "workspace metadata path is not absolute: {}",
                metadata.workspace_path.display()
            );
        }
        let expected_id = compute_workspace_id(&metadata.workspace_path);
        if metadata.workspace_id != expected_id {
            anyhow::bail!("workspace metadata ID does not match its recorded path");
        }
        if !matches!(
            metadata.short_id.len(),
            LEGACY_RESOURCE_ID_LEN | RESOURCE_ID_LEN
        ) || !metadata.workspace_id.starts_with(&metadata.short_id)
        {
            anyhow::bail!("workspace metadata short ID does not match its workspace ID");
        }
        if metadata.container_prefix != format!("eph-{}", metadata.short_id) {
            anyhow::bail!("workspace metadata container prefix does not match its short ID");
        }
        Ok(metadata)
    }
}

/// A workspace: a directory containing a `.eph` file.
///
/// Each workspace gets a stable [`id`](Self::id) derived from the SHA-256 of its
/// canonical path, so multiple checkouts of the same project at different paths
/// never collide on container or volume names. Construct one with
/// [`Workspace::from_path`] (an exact directory) or [`Workspace::find_from_path`]
/// / [`Workspace::find_from_cwd`] (search upwards for a `.eph` file).
#[derive(Debug, Clone)]
pub struct Workspace {
    /// Absolute, canonicalized path to the workspace directory.
    pub path: PathBuf,
    /// Unique identifier for this workspace (hex SHA-256 of [`path`](Self::path)).
    pub id: String,
    /// Hex prefix of [`id`](Self::id), used for display and resource naming.
    /// New workspaces use 16 characters. A workspace with verified legacy state
    /// keeps its existing 8-character namespace until `eph clean` removes it.
    pub short_id: String,
}

impl Workspace {
    /// Create a workspace from a directory path.
    ///
    /// The path is canonicalized, so the resulting [`id`](Self::id) is stable
    /// regardless of how the directory was addressed (relative path, symlink,
    /// etc.). On Windows the canonical form omits the extended-length `\\?\`
    /// prefix (via `dunce`) whenever a plain `C:\...` path exists, so the stored
    /// path is one Docker and the display code can use directly.
    ///
    /// # Errors
    ///
    /// Returns an error if `path` cannot be canonicalized, `EPH_STATE_ROOT` is
    /// invalid, or legacy workspace state cannot be verified safely.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> anyhow::Result<()> {
    /// use eph::Workspace;
    ///
    /// let ws = Workspace::from_path(".")?;
    /// println!("workspace id: {}", ws.short_id);
    /// # Ok(())
    /// # }
    /// ```
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        // dunce::canonicalize, not std's: on Windows std returns the
        // extended-length `\\?\C:\...` form, which Docker rejects as a bind-mount
        // source and which leaks into display output. dunce yields a plain
        // `C:\...` path whenever one exists. On Unix it is std::fs::canonicalize.
        let path = dunce::canonicalize(path.as_ref()).with_context(|| {
            format!(
                "failed to resolve workspace path: {}",
                path.as_ref().display()
            )
        })?;

        let id = compute_workspace_id(&path);
        let short_id = resource_id(&id)?;

        Ok(Workspace { path, id, short_id })
    }

    /// Find the workspace by walking up from the current directory.
    ///
    /// Convenience wrapper over [`find_from_path`](Self::find_from_path) that
    /// starts at the process's current working directory.
    ///
    /// # Errors
    ///
    /// Returns an error if the current directory cannot be determined, or if no
    /// `.eph` file is found in it or any parent directory (see
    /// [`find_from_path`](Self::find_from_path)).
    pub fn find_from_cwd() -> Result<Self> {
        let cwd = std::env::current_dir().context("failed to get current directory")?;
        Self::find_from_path(&cwd)
    }

    /// Find the workspace by walking up from a given directory.
    ///
    /// Starts at `start` and ascends through parent directories, returning the
    /// first one that contains a `.eph` file (via
    /// [`from_path`](Self::from_path)).
    ///
    /// # Errors
    ///
    /// Returns an error if no `.eph` file is found in `start` or any of its
    /// ancestors, or if the directory that does contain one cannot be
    /// canonicalized (see [`from_path`](Self::from_path)).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> anyhow::Result<()> {
    /// use eph::Workspace;
    /// use std::path::Path;
    ///
    /// let ws = Workspace::find_from_path(Path::new("."))?;
    /// println!("found .eph at {}", ws.eph_file_path().display());
    /// # Ok(())
    /// # }
    /// ```
    pub fn find_from_path(start: &Path) -> Result<Self> {
        let mut current = start.to_path_buf();

        loop {
            let eph_file = current.join(EPH_FILE);
            if eph_file.exists() {
                return Self::from_path(&current);
            }

            if !current.pop() {
                anyhow::bail!(
                    "no .eph file found in {} or any parent directory",
                    start.display()
                );
            }
        }
    }

    /// Get the path to the .eph file
    #[must_use]
    pub fn eph_file_path(&self) -> PathBuf {
        self.path.join(EPH_FILE)
    }

    /// The configuration files this workspace loads, lowest precedence first.
    /// See [`config_layers`].
    #[must_use]
    pub fn config_layers(&self) -> Vec<PathBuf> {
        config_layers(&self.path)
    }

    /// Where an `env-file=` path, as written, lives on disk. See
    /// [`env_file_path`].
    #[must_use]
    pub fn env_file_path(&self, written: &str) -> PathBuf {
        env_file_path(&self.path, written)
    }

    /// Load the workspace's effective configuration. See [`load_config`].
    ///
    /// # Errors
    ///
    /// Returns an error if a layer cannot be read or the merged result does not
    /// parse.
    pub fn load_config(&self) -> Result<EphFile> {
        load_config(&self.path)
    }

    /// Get a container name prefix for this workspace
    #[must_use]
    pub fn container_prefix(&self) -> String {
        format!("eph-{}", self.short_id)
    }

    /// Get a full container name for a service
    #[must_use]
    pub fn container_name(&self, service: &str) -> String {
        format!("{}-{}", self.container_prefix(), service)
    }

    /// Get a volume name for a service
    #[must_use]
    pub fn volume_name(&self, service: &str, volume_name: &str) -> String {
        format!("{}-{}-{}", self.container_prefix(), service, volume_name)
    }

    /// Get the state directory for this workspace.
    ///
    /// This is `<local data dir>/eph/<short_id>`, where the per-workspace
    /// [`short_id`](Self::short_id) keeps state for different checkouts apart.
    ///
    /// # Errors
    ///
    /// Returns an error if the platform's local data directory cannot be
    /// determined.
    pub fn state_dir(&self) -> Result<PathBuf> {
        Ok(state_root()?.join(&self.short_id))
    }

    pub(crate) async fn save_metadata(&self) -> Result<()> {
        let state_dir = self.state_dir()?;
        tokio::fs::create_dir_all(&state_dir)
            .await
            .with_context(|| {
                format!("failed to create state directory: {}", state_dir.display())
            })?;
        let path = state_dir.join(WORKSPACE_METADATA_FILE);
        let contents = serde_json::to_string_pretty(&WorkspaceMetadata::for_workspace(self))
            .context("failed to serialize workspace metadata")?;
        tokio::fs::write(&path, contents)
            .await
            .with_context(|| format!("failed to write workspace metadata: {}", path.display()))
    }

    /// Refresh `last_seen` in the workspace metadata if the workspace already
    /// has state. Read-only commands (`env`, `run`, `status`) call this so a
    /// workspace that is consulted every day never reads as idle to
    /// `eph system prune --idle`, while a checkout that has never run `up`
    /// gains no state directory.
    ///
    /// # Errors
    ///
    /// Returns an error if the state directory cannot be resolved or the
    /// metadata file cannot be written.
    pub async fn touch_metadata(&self) -> Result<()> {
        if self.state_dir()?.join(WORKSPACE_METADATA_FILE).is_file() {
            self.save_metadata().await?;
        }
        Ok(())
    }

    /// Get the directory holding captured `run=` service logs.
    ///
    /// This is `<state_dir>/logs`. Because it lives under
    /// [`state_dir`](Self::state_dir), `eph clean` removes it along with the
    /// rest of the workspace's persisted state -- no separate cleanup path is
    /// needed.
    ///
    /// # Errors
    ///
    /// Returns an error if the platform's local data directory cannot be
    /// determined (see [`state_dir`](Self::state_dir)).
    pub fn logs_dir(&self) -> Result<PathBuf> {
        Ok(self.state_dir()?.join("logs"))
    }

    /// Get the path to a `run=` service's captured log file.
    ///
    /// This is `<state_dir>/logs/<service>.log`. Docker- and compose-backed
    /// services keep their logs in the daemon (read via `docker logs`); only
    /// `run=` services, which eph spawns directly, are captured here.
    ///
    /// # Errors
    ///
    /// Returns an error if the platform's local data directory cannot be
    /// determined (see [`state_dir`](Self::state_dir)).
    pub fn log_file_path(&self, service: &str) -> Result<PathBuf> {
        Ok(self.logs_dir()?.join(format!("{service}.log")))
    }

    /// Get the path where a Docker- or compose-backed service's output is saved
    /// when its start fails.
    ///
    /// This is `<state_dir>/logs/failed-starts/<service>.log`. A failed start is
    /// torn down before `eph up` returns, and its container logs go with it, so
    /// eph copies them here first; `eph logs <service>` reads this file until
    /// the service next starts. It sits apart from the `run=` capture files so
    /// a service that changes source type never shows the other kind's output.
    ///
    /// # Errors
    ///
    /// Returns an error if the platform's local data directory cannot be
    /// determined (see [`state_dir`](Self::state_dir)).
    pub fn failed_start_log_path(&self, service: &str) -> Result<PathBuf> {
        Ok(self
            .logs_dir()?
            .join("failed-starts")
            .join(format!("{service}.log")))
    }
}

/// The configuration files a workspace at `dir` loads on this host, lowest
/// precedence first. See [`config_layers_for`].
#[must_use]
pub fn config_layers(dir: &Path) -> Vec<PathBuf> {
    config_layers_for(dir, &HostPlatform::current())
}

/// The configuration files a workspace at `dir` loads on `platform`, lowest
/// precedence first: always the base `.eph`, then each optional override that
/// exists, in this order:
///
/// 1. `.eph.<os>`, such as `.eph.linux`
/// 2. `.eph.<os>.<arch>`, such as `.eph.linux.arm64`
/// 3. `.eph.<os>.<arch>.<variant>`, such as `.eph.linux.arm64.v8`, when the
///    variant is known
/// 4. `.eph.local`
///
/// See [`HostPlatform::override_files`] for how the platform names are spelled.
#[must_use]
pub fn config_layers_for(dir: &Path, platform: &HostPlatform) -> Vec<PathBuf> {
    let mut layers = vec![dir.join(EPH_FILE)];
    layers.extend(
        platform
            .override_files()
            .into_iter()
            .chain([LOCAL_EPH_FILE.to_string()])
            .map(|name| dir.join(name))
            .filter(|path| path.exists()),
    );
    layers
}

/// Load the effective configuration of the workspace at `dir`: the base `.eph`
/// with every override in [`config_layers`] merged over it, each layer above
/// the env files it imports (see [`parser::parse_layers`]). Every command that
/// reads workspace configuration goes through here, so they all see the same
/// merged file.
///
/// # Errors
///
/// Returns an error if a layer or an imported env file cannot be read
/// (including a missing base `.eph`) or the merged result does not parse.
pub fn load_config(dir: &Path) -> Result<EphFile> {
    let paths = config_layers(dir);
    let mut files = Vec::with_capacity(paths.len());
    for path in &paths {
        let contents = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        files.push((name, contents));
    }
    let layers: Vec<Layer<'_>> = files
        .iter()
        .map(|(name, contents)| Layer {
            name,
            contents,
            per_checkout: name == LOCAL_EPH_FILE,
        })
        .collect();
    let mut read_env_file = |written: &str| {
        let path = env_file_path(dir, written);
        std::fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))
    };
    parser::parse_layers(&layers, &mut read_env_file).with_context(|| {
        // "failed to parse /repo/.eph" or "... /repo/.eph merged with .eph.local";
        // the inner error names the layer at fault.
        let mut message = format!("failed to parse {}", paths[0].display());
        if files.len() > 1 {
            let overrides: Vec<&str> = files[1..].iter().map(|(name, _)| name.as_str()).collect();
            message.push_str(&format!(" merged with {}", overrides.join(", ")));
        }
        message
    })
}

/// Where an `env-file=` path, as written in the configuration, lives on disk:
/// relative paths resolve against the workspace directory (the one holding
/// `.eph`), never the caller's working directory.
#[must_use]
pub fn env_file_path(dir: &Path, written: &str) -> PathBuf {
    dir.join(written)
}

/// Compute a unique ID for a workspace based on its path
pub(crate) fn compute_workspace_id(path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    hex::encode(hasher.finalize())
}

/// Select a collision-resistant resource namespace without orphaning resources
/// created by an earlier eight-character eph release.
///
/// Existing legacy state is reused only when its full workspace ID proves that
/// it belongs to this path. An unreadable legacy directory is an error because
/// silently switching namespaces could duplicate running services and strand
/// named volumes. After `eph clean` removes the legacy state, the next command
/// adopts the 16-character namespace.
fn resource_id(workspace_id: &str) -> Result<String> {
    let current = workspace_id[..RESOURCE_ID_LEN].to_string();
    let legacy = workspace_id[..LEGACY_RESOURCE_ID_LEN].to_string();
    let root = state_root()?;
    let legacy_dir = root.join(&legacy);
    if !legacy_dir.exists() {
        return Ok(current);
    }

    let metadata_path = legacy_dir.join(WORKSPACE_METADATA_FILE);
    let contents = std::fs::read_to_string(&metadata_path).with_context(|| {
        format!(
            "legacy eph state at {} cannot be verified; use the eph version that created it to run `eph clean`",
            legacy_dir.display()
        )
    })?;
    let metadata: WorkspaceMetadata = serde_json::from_str(&contents).with_context(|| {
        format!(
            "legacy eph state at {} cannot be verified; use the eph version that created it to run `eph clean`",
            legacy_dir.display()
        )
    })?;
    if metadata.workspace_id != workspace_id {
        return Ok(current);
    }

    let current_dir = root.join(&current);
    if current_dir.exists() {
        anyhow::bail!(
            "workspace has state in both legacy namespace '{}' and current namespace '{}'; use the eph version that created the legacy state to run `eph clean`, then retry",
            legacy,
            current
        );
    }
    Ok(legacy)
}

/// The root directory holding every workspace's persisted state: one
/// `<short_id>` subdirectory per workspace, each with its `state.json` and
/// `workspace.json`.
///
/// Honors `EPH_STATE_ROOT` as an absolute-path override, checked first; unset
/// or empty, this is `<local data dir>/eph`. The override is what lets an
/// integration test point a whole `eph` invocation at a throwaway directory
/// instead of the real per-user data directory, and lets a user relocate
/// eph's state entirely (a non-default disk, a synced folder, and so on).
///
/// # Errors
///
/// Returns an error if `EPH_STATE_ROOT` is relative, or if it is unset (or
/// empty) and the platform's local data directory cannot be determined.
pub fn state_root() -> Result<PathBuf> {
    if let Some(root) = env_nonempty("EPH_STATE_ROOT") {
        let root = PathBuf::from(root);
        if !root.is_absolute() {
            anyhow::bail!(
                "EPH_STATE_ROOT must be an absolute path: {}",
                root.display()
            );
        }
        return Ok(root);
    }
    Ok(dirs::data_local_dir()
        .context("failed to determine local data directory")?
        .join("eph"))
}

/// Read an environment variable, treating unset or all-whitespace as absent so
/// an empty override never shadows the default.
fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Write `names` (all empty) into a fresh directory.
    fn dir_with(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        dir
    }

    fn layer_names(dir: &Path, platform: &HostPlatform) -> Vec<String> {
        config_layers_for(dir, platform)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    /// With every candidate present, precedence runs base, OS, architecture,
    /// variant, then `.eph.local`, whatever order the files were created in;
    /// other platforms' files are never loaded.
    #[test]
    fn config_layers_run_from_base_through_platform_to_local() {
        let dir = dir_with(&[
            ".eph.local",
            ".eph.linux.arm64.v8",
            ".eph.linux.arm64",
            ".eph.linux",
            ".eph",
            ".eph.linux.amd64",
            ".eph.windows",
            ".eph.windows.amd64",
            ".eph.darwin",
        ]);
        assert_eq!(
            layer_names(dir.path(), &HostPlatform::from_rust("linux", "aarch64")),
            [
                ".eph",
                ".eph.linux",
                ".eph.linux.arm64",
                ".eph.linux.arm64.v8",
                ".eph.local"
            ]
        );
        assert_eq!(
            layer_names(dir.path(), &HostPlatform::from_rust("linux", "x86_64")),
            [".eph", ".eph.linux", ".eph.linux.amd64", ".eph.local"]
        );
        assert_eq!(
            layer_names(dir.path(), &HostPlatform::from_rust("windows", "x86_64")),
            [".eph", ".eph.windows", ".eph.windows.amd64", ".eph.local"]
        );
        assert_eq!(
            layer_names(dir.path(), &HostPlatform::from_rust("macos", "aarch64")),
            [".eph", ".eph.darwin", ".eph.local"]
        );
    }

    /// Missing override files are skipped, so any one level can be used alone.
    #[test]
    fn config_layers_skip_missing_overrides() {
        let linux_arm = HostPlatform::from_rust("linux", "aarch64");
        let dir = dir_with(&[".eph"]);
        assert_eq!(layer_names(dir.path(), &linux_arm), [".eph"]);
        let dir = dir_with(&[".eph", ".eph.linux.arm64.v8"]);
        assert_eq!(
            layer_names(dir.path(), &linux_arm),
            [".eph", ".eph.linux.arm64.v8"]
        );
        let dir = dir_with(&[".eph", ".eph.linux.arm64"]);
        assert_eq!(
            layer_names(dir.path(), &linux_arm),
            [".eph", ".eph.linux.arm64"]
        );
    }

    /// Serializes the `EPH_STATE_ROOT` tests below: `std::env::set_var` mutates
    /// process-wide state, and `cargo test` runs tests concurrently, so two of
    /// these could otherwise race each other's view of the environment.
    static ENV_STATE_ROOT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn state_root_honors_the_eph_state_root_override() {
        let _guard = ENV_STATE_ROOT_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: serialized by ENV_STATE_ROOT_LOCK against the other test in
        // this module that touches EPH_STATE_ROOT; no other test reads it.
        unsafe {
            std::env::set_var("EPH_STATE_ROOT", dir.path());
        }
        let root = state_root();
        unsafe {
            std::env::remove_var("EPH_STATE_ROOT");
        }
        assert_eq!(root.unwrap(), dir.path());
    }

    #[test]
    fn state_root_ignores_an_empty_override() {
        let _guard = ENV_STATE_ROOT_LOCK.lock().unwrap();
        // SAFETY: see state_root_honors_the_eph_state_root_override.
        unsafe {
            std::env::set_var("EPH_STATE_ROOT", "   ");
        }
        let root = state_root();
        unsafe {
            std::env::remove_var("EPH_STATE_ROOT");
        }
        // An all-whitespace override must fall back to the real default rather
        // than resolving to a bogus path built from blank text.
        assert!(root.is_ok());
        assert_ne!(root.unwrap(), PathBuf::from("   "));
    }

    #[test]
    fn state_root_rejects_a_relative_override() {
        let _guard = ENV_STATE_ROOT_LOCK.lock().unwrap();
        // SAFETY: see state_root_honors_the_eph_state_root_override.
        unsafe {
            std::env::set_var("EPH_STATE_ROOT", "relative/eph-state");
        }
        let error = state_root().expect_err("relative state root must be rejected");
        unsafe {
            std::env::remove_var("EPH_STATE_ROOT");
        }
        assert!(error.to_string().contains("must be an absolute path"));
    }

    #[test]
    fn test_workspace_id_is_deterministic() {
        let path = Path::new("/home/user/projects/myapp");
        let id1 = compute_workspace_id(path);
        let id2 = compute_workspace_id(path);
        assert_eq!(id1, id2);
    }

    #[test]
    fn test_different_paths_different_ids() {
        let id1 = compute_workspace_id(Path::new("/home/user/projects/app1"));
        let id2 = compute_workspace_id(Path::new("/home/user/projects/app2"));
        assert_ne!(id1, id2);
    }

    #[test]
    fn new_workspace_resource_ids_use_sixteen_hex_characters() {
        let _guard = ENV_STATE_ROOT_LOCK.lock().unwrap();
        let root = tempfile::tempdir().unwrap();
        // SAFETY: serialized with every EPH_STATE_ROOT test in this module.
        unsafe {
            std::env::set_var("EPH_STATE_ROOT", root.path());
        }
        let id = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let resource = resource_id(id);
        unsafe {
            std::env::remove_var("EPH_STATE_ROOT");
        }
        assert_eq!(resource.unwrap(), "abcdef0123456789");
    }

    #[test]
    fn verified_legacy_state_keeps_its_namespace() {
        let _guard = ENV_STATE_ROOT_LOCK.lock().unwrap();
        let root = tempfile::tempdir().unwrap();
        let id = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let legacy_dir = root.path().join("abcdef01");
        std::fs::create_dir(&legacy_dir).unwrap();
        let metadata = WorkspaceMetadata {
            schema: WORKSPACE_METADATA_SCHEMA,
            workspace_id: id.to_string(),
            short_id: "abcdef01".to_string(),
            workspace_path: PathBuf::from("/workspace"),
            container_prefix: "eph-abcdef01".to_string(),
            last_seen_unix_secs: 0,
        };
        std::fs::write(
            legacy_dir.join(WORKSPACE_METADATA_FILE),
            serde_json::to_string(&metadata).unwrap(),
        )
        .unwrap();
        // SAFETY: serialized with every EPH_STATE_ROOT test in this module.
        unsafe {
            std::env::set_var("EPH_STATE_ROOT", root.path());
        }
        let resource = resource_id(id);
        unsafe {
            std::env::remove_var("EPH_STATE_ROOT");
        }
        assert_eq!(resource.unwrap(), "abcdef01");
    }

    #[test]
    fn unverifiable_legacy_state_blocks_a_namespace_switch() {
        let _guard = ENV_STATE_ROOT_LOCK.lock().unwrap();
        let root = tempfile::tempdir().unwrap();
        let id = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        std::fs::create_dir(root.path().join("abcdef01")).unwrap();
        // SAFETY: serialized with every EPH_STATE_ROOT test in this module.
        unsafe {
            std::env::set_var("EPH_STATE_ROOT", root.path());
        }
        let error = resource_id(id).expect_err("unverifiable legacy state must block");
        unsafe {
            std::env::remove_var("EPH_STATE_ROOT");
        }
        assert!(error.to_string().contains("cannot be verified"));
    }

    #[test]
    fn another_workspaces_legacy_prefix_does_not_block_the_current_namespace() {
        let _guard = ENV_STATE_ROOT_LOCK.lock().unwrap();
        let root = tempfile::tempdir().unwrap();
        let id = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let legacy_dir = root.path().join("abcdef01");
        std::fs::create_dir(&legacy_dir).unwrap();
        let metadata = WorkspaceMetadata {
            schema: WORKSPACE_METADATA_SCHEMA,
            workspace_id: format!("abcdef01{}", "0".repeat(56)),
            short_id: "abcdef01".to_string(),
            workspace_path: PathBuf::from("/different-workspace"),
            container_prefix: "eph-abcdef01".to_string(),
            last_seen_unix_secs: 0,
        };
        std::fs::write(
            legacy_dir.join(WORKSPACE_METADATA_FILE),
            serde_json::to_string(&metadata).unwrap(),
        )
        .unwrap();
        // SAFETY: serialized with every EPH_STATE_ROOT test in this module.
        unsafe {
            std::env::set_var("EPH_STATE_ROOT", root.path());
        }
        let resource = resource_id(id);
        unsafe {
            std::env::remove_var("EPH_STATE_ROOT");
        }
        assert_eq!(resource.unwrap(), "abcdef0123456789");
    }

    #[test]
    fn workspace_metadata_records_prune_lookup_fields() {
        let workspace = Workspace {
            path: PathBuf::from("/home/user/projects/app"),
            id: "abcdef0123456789".to_string(),
            short_id: "abcdef0123456789".to_string(),
        };

        let metadata = WorkspaceMetadata::for_workspace(&workspace);

        assert_eq!(metadata.schema, WORKSPACE_METADATA_SCHEMA);
        assert_eq!(metadata.workspace_id, workspace.id);
        assert_eq!(metadata.short_id, workspace.short_id);
        assert_eq!(metadata.workspace_path, workspace.path);
        assert_eq!(metadata.container_prefix, "eph-abcdef0123456789");
    }

    #[test]
    fn workspace_metadata_parse_rejects_inconsistent_identity_fields() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::from_path(dir.path()).unwrap();
        let metadata = WorkspaceMetadata::for_workspace(&workspace);
        let valid = serde_json::to_value(&metadata).unwrap();

        for (field, replacement) in [
            ("schema", serde_json::json!(99)),
            ("workspace_id", serde_json::json!("0".repeat(64))),
            ("short_id", serde_json::json!("deadbeefdeadbeef")),
            ("container_prefix", serde_json::json!("eph-unrelated")),
        ] {
            let mut changed = valid.clone();
            changed[field] = replacement;
            let error = WorkspaceMetadata::parse(&changed.to_string())
                .expect_err("inconsistent metadata should not cross the parse boundary");
            assert!(
                error.to_string().contains("workspace metadata")
                    || error
                        .to_string()
                        .contains("unsupported workspace metadata schema"),
                "unexpected error for {field}: {error:#}"
            );
        }
    }
}
