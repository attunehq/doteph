//! Reaching the daemon through a docker CLI context.
//!
//! `src/docker.rs` unit-tests how a context is resolved; this proves the real
//! binary can talk to a daemon once it has picked one. The two connection
//! paths differ in a way only a live daemon shows: bollard's defaults send
//! unversioned requests, while a context's client is pinned to bollard's own
//! API version, which a daemon older than that refuses ("client version is too
//! new") unless eph negotiates first. Against a daemon at or above bollard's
//! version the test still passes, it just cannot catch that regression.
//!
//! Unix only: the context points at a unix socket, and the Windows CI job has
//! no daemon.

#![cfg(unix)]

use sha2::{Digest, Sha256};
use tokio::process::Command;

use crate::common::TestWorkspace;

/// The socket the default connection path uses: a `unix://` `DOCKER_HOST`,
/// else the platform default.
fn daemon_socket() -> String {
    std::env::var("DOCKER_HOST")
        .ok()
        .filter(|host| host.starts_with("unix://"))
        .unwrap_or_else(|| "unix:///var/run/docker.sock".to_string())
}

/// Write a docker CLI config whose current context is `name`, pointing at
/// `host`, laid out the way `docker context create` writes it.
fn write_context_config(config_dir: &std::path::Path, name: &str, host: &str) {
    let meta_dir = config_dir
        .join("contexts")
        .join("meta")
        .join(hex::encode(Sha256::digest(name.as_bytes())));
    std::fs::create_dir_all(&meta_dir).unwrap();
    let meta = serde_json::json!({
        "Name": name,
        "Metadata": {},
        "Endpoints": { "docker": { "Host": host, "SkipTLSVerify": false } },
    });
    std::fs::write(meta_dir.join("meta.json"), meta.to_string()).unwrap();
    let config = serde_json::json!({ "currentContext": name });
    std::fs::write(config_dir.join("config.json"), config.to_string()).unwrap();
}

#[tokio::test]
async fn test_reaches_daemon_through_docker_context() {
    let workspace = TestWorkspace::new("[redis]\nimage=redis:7-alpine\nport=6379\n");
    let config_dir = tempfile::TempDir::new().unwrap();
    write_context_config(config_dir.path(), "eph-test", &daemon_socket());

    let output = Command::new(env!("CARGO_BIN_EXE_eph"))
        .arg("status")
        .current_dir(workspace.path())
        .env_remove("DOCKER_HOST")
        .env_remove("DOCKER_CONTEXT")
        .env("DOCKER_CONFIG", config_dir.path())
        .output()
        .await
        .expect("Failed to run eph");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "eph status through a docker context failed:\n{stderr}"
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("redis"),
        "status should list the workspace's service"
    );
}
