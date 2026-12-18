//! `start=manual` keeps a service out of bare `eph up`, `eph dev`, and bare
//! `eph logs`, while naming it or its role still starts it (issue #185).
//!
//! The fixture is the issue's shape: a dev stack plus a smoke stack whose
//! compose file only interpolates with an input that the smoke script supplies.
//! Any bare command that touched the smoke stack would fail on that variable.

use std::time::Duration;

use crate::common::{self, TestWorkspace};

const SMOKE_EPH: &str = "\
[roles_order]
app=
smoke=

[web]
run=sleep 600
start=auto
role=app

[smoke-driver]
run=sleep 600
start=manual
role=smoke

[smoke]
compose=smoke.yaml
start=manual
role=smoke
";

const SMOKE_COMPOSE: &str = r#"services:
  app:
    image: ${APP_IMAGE:?set APP_IMAGE to the image under test}
    command: ["sleep", "300"]
"#;

fn smoke_workspace() -> TestWorkspace {
    let ws = TestWorkspace::new(SMOKE_EPH);
    ws.write_file("smoke.yaml", SMOKE_COMPOSE);
    ws
}

#[cfg(unix)]
#[tokio::test]
async fn bare_commands_skip_manual_services_and_naming_starts_them() {
    let ws = smoke_workspace();

    let check = ws.eph_ok(&["check"]).await;
    assert!(check.contains("Bring-up order: web\n"), "{check}");
    assert!(
        check.contains("Started only when named (start=manual): smoke-driver, smoke"),
        "{check}"
    );

    // Bare `eph up` starts only the default set, so the smoke stack's missing
    // variable never comes up.
    ws.eph_ok(&["up"]).await;
    let status = ws.eph_ok(&["status"]).await;
    assert!(status.contains("Running services:\n  web"), "{status}");
    assert!(status.contains("  smoke (start=manual)"), "{status}");
    assert!(status.contains("  smoke-driver (start=manual)"), "{status}");

    // Bare `eph logs` leaves out the never-started manual services instead of
    // failing on the compose file.
    let logs = ws.eph(&["logs"]).await;
    let stderr = String::from_utf8_lossy(&logs.stderr);
    assert!(logs.status.success(), "bare eph logs failed: {stderr}");
    assert!(!stderr.contains("APP_IMAGE"), "{stderr}");

    // Naming the role starts both of its services, given the smoke input.
    let up = ws
        .eph_with_envs(&["up", "--role", "smoke"], &[("APP_IMAGE", "alpine:3.21")])
        .await;
    assert!(
        up.status.success(),
        "eph up --role smoke failed: {}",
        String::from_utf8_lossy(&up.stderr)
    );
    let status = ws.eph_ok(&["status"]).await;
    assert!(!status.contains("Stopped services"), "{status}");

    // Once started, a manual run= service has logs, so bare `eph logs` shows
    // it again.
    let names = common::retry_until(Duration::from_secs(5), || async {
        let out = ws.eph(&["logs", "smoke-driver"]).await;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).to_string())
        }
    })
    .await;
    assert!(names.is_ok(), "eph logs smoke-driver: {names:?}");

    ws.clean().await;
}

#[cfg(unix)]
#[tokio::test]
async fn bare_up_with_only_manual_services_starts_nothing() {
    let ws = TestWorkspace::new("[smoke]\nrun=sleep 600\nstart=manual\n");
    let out = ws.eph(&["up"]).await;
    assert!(out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Every service is start=manual (smoke)"),
        "{stderr}"
    );
    let status = ws.eph_ok(&["status"]).await;
    assert!(
        status.contains("smoke (not started, start=manual)"),
        "{status}"
    );
}

// `eph dev` foregrounds the only automatic run= service (the manual
// `smoke-driver` is not a candidate) and leaves the smoke stack down.
#[cfg(unix)]
#[tokio::test]
async fn dev_skips_manual_services() {
    use std::process::Stdio;
    use tokio::process::Command;

    let ws = smoke_workspace();
    let mut child = Command::new(env!("CARGO_BIN_EXE_eph"))
        .arg("dev")
        .current_dir(ws.path())
        .env_remove("APP_IMAGE")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn eph dev");

    let running = common::retry_until(Duration::from_secs(20), || async {
        let status = ws.eph_ok(&["status"]).await;
        if status.contains("Running services:\n  web") {
            Ok(status)
        } else {
            Err(status)
        }
    })
    .await;
    let status = match running {
        Ok(status) => status,
        Err(status) => {
            let _ = child.kill().await;
            let output = child.wait_with_output().await.expect("eph dev output");
            panic!(
                "eph dev never brought up web:\n{status:?}\nstderr: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    };
    assert!(status.contains("  smoke (start=manual)"), "{status}");
    assert!(status.contains("  smoke-driver (start=manual)"), "{status}");

    let pid = child.id().expect("dev child has a pid") as libc::pid_t;
    // SAFETY: kill takes plain integers and has no memory-safety preconditions;
    // SIGTERM to a live child is well-defined.
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
    let exit = tokio::time::timeout(Duration::from_secs(20), child.wait())
        .await
        .expect("eph dev should exit promptly after SIGTERM")
        .expect("waiting on eph dev failed");
    assert!(exit.success(), "eph dev exited {exit:?}");
}
