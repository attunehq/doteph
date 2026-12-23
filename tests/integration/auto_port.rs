//! `port=auto` services that really listen on their port.
//!
//! A fixture that only sleeps leaves its port free, which hides every bug that
//! depends on the service's own process holding it (issue #196).
//!
//! The port-conflict fixtures below need no real conflict: eph recognizes one
//! by what a dead process printed, so an app that prints that message on its
//! first start is always relaunched on a fresh port (issue #197).

use std::time::Duration;

use tokio::time::sleep;

use crate::common::{self, TestWorkspace, extract_port};

/// A `run=` command that exits with a port conflict the first time, and stays
/// up after that.
const LOSES_ITS_FIRST_PORT: &str = "if [ -f lost ]; then exec sleep 600; \
     else touch lost; echo 'address already in use'; exit 1; fi";

/// The lines a fixture has written to `name` in its workspace so far.
fn lines(ws: &TestWorkspace, name: &str) -> Vec<String> {
    std::fs::read_to_string(ws.path().join(name))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// An app that records each start in `starts.log`, then serves HTTP on `$PORT`.
/// `extra` is added to its section.
fn listening_app(extra: &str) -> String {
    format!(
        "[web]\n\
         run=echo start >> starts.log; exec python3 -m http.server --bind 127.0.0.1 $PORT\n\
         port=auto\n\
         env.PORT=${{web.port}}\n\
         healthcheck=curl -fsS -o /dev/null http://127.0.0.1:${{web.port}}/\n\
         {extra}\n\
         [env]\n\
         APP_URL=http://localhost:${{web.port}}\n"
    )
}

async fn web_port(ws: &TestWorkspace) -> u16 {
    extract_port(&ws.env_json().await["APP_URL"]).expect("APP_URL should contain a port")
}

fn starts(ws: &TestWorkspace) -> usize {
    lines(ws, "starts.log").len()
}

#[tokio::test]
async fn second_up_leaves_an_unchanged_listening_app_alone() {
    let ws = TestWorkspace::new(&listening_app(""));

    ws.eph_ok(&["up"]).await;
    let first = web_port(&ws).await;
    ws.eph_ok(&["up"]).await;

    assert_eq!(web_port(&ws).await, first, "the app's URL must not move");
    assert_eq!(starts(&ws), 1, "an unchanged app must not restart");
    ws.eph_ok(&["down"]).await;
}

#[tokio::test]
async fn config_change_restarts_a_listening_app_on_the_same_port() {
    let ws = TestWorkspace::new(&listening_app(""));

    ws.eph_ok(&["up"]).await;
    let first = web_port(&ws).await;
    ws.write_file(".eph", &listening_app("env.MODE=changed\n"));
    ws.eph_ok(&["up"]).await;

    assert_eq!(starts(&ws), 2, "a changed app must restart");
    assert_eq!(web_port(&ws).await, first, "the app's URL must not move");
    ws.eph_ok(&["down"]).await;
}

#[tokio::test]
async fn relaunch_on_a_new_port_restarts_services_started_with_the_old_one() {
    let ws = TestWorkspace::new(&format!(
        "[first]\n\
         run=echo $SECOND >> first.log; exec sleep 600\n\
         env.SECOND=${{second.port}}\n\
         pre-start=echo $SECOND >> first-hook.log\n\
         \n\
         [unrelated]\n\
         image=alpine:3.21\n\
         command=sleep 600\n\
         \n\
         [second]\n\
         run={LOSES_ITS_FIRST_PORT}\n\
         port=auto\n"
    ));

    let up = ws.eph(&["up"]).await;
    let stderr = String::from_utf8_lossy(&up.stderr);
    assert!(up.status.success(), "{stderr}");
    assert_eq!(
        stderr.matches("Creating service unrelated").count(),
        1,
        "a service that does not use the port must not restart: {stderr}"
    );
    let status = ws.eph_ok(&["status"]).await;
    let second = extract_port(&status)
        .expect("second should be running on a port")
        .to_string();

    let given = lines(&ws, "first.log");
    assert_eq!(given.len(), 2, "first should restart exactly once");
    assert_ne!(given[0], second, "the relaunch should have moved the port");
    assert_eq!(given[1], second, "first should end up with the live port");
    assert_eq!(
        lines(&ws, "first-hook.log"),
        given,
        "the restart should run first's pre-start hook with the live port"
    );

    // Nothing is stale any more, so another `eph up` changes nothing.
    ws.eph_ok(&["up"]).await;
    assert_eq!(lines(&ws, "first.log").len(), 2);
    ws.clean().await;
}

/// The container is recreated for the app's new port, which publishes it on a
/// new host port, which the app in turn has to be restarted for.
#[tokio::test]
async fn relaunch_settles_a_container_and_an_app_that_name_each_other() {
    let ws = TestWorkspace::new(&format!(
        "[proxy]\n\
         image=alpine:3.21\n\
         command=sleep 600\n\
         port=8080\n\
         env.UPSTREAM=${{web.port}}\n\
         \n\
         [web]\n\
         run=echo $PROXY >> web.log; {LOSES_ITS_FIRST_PORT}\n\
         port=auto\n\
         env.PROXY=${{proxy.port}}\n\
         \n\
         [env]\n\
         WEB=http://localhost:${{web.port}}\n\
         PROXY=http://localhost:${{proxy.port}}\n"
    ));

    ws.eph_ok(&["up"]).await;
    let env = ws.env_json().await;
    let web = extract_port(&env["WEB"]).unwrap();
    let proxy = extract_port(&env["PROXY"]).unwrap();

    assert_eq!(
        lines(&ws, "web.log").last(),
        Some(&proxy.to_string()),
        "the app should end up with the container's live port"
    );
    let info = ws.eph_ok(&["info"]).await;
    let prefix = info
        .lines()
        .find_map(|line| line.strip_prefix("Container prefix: "))
        .expect("eph info prints the container prefix");
    let containers = common::docker_container_names(&format!("{prefix}-proxy")).await;
    let inspect = tokio::process::Command::new("docker")
        .args(["inspect", "--format", "{{json .Config.Env}}"])
        .args(&containers)
        .output()
        .await
        .expect("run docker inspect");
    let container_env = String::from_utf8_lossy(&inspect.stdout);
    assert!(
        container_env.contains(&format!("\"UPSTREAM={web}\"")),
        "the container should end up with the app's live port {web}: {container_env}"
    );
    ws.clean().await;
}

#[tokio::test]
async fn dev_restarts_backing_services_when_the_foreground_app_moves() {
    let ws = TestWorkspace::new(&format!(
        "[worker]\n\
         run=echo $WEB_PORT >> worker.log; exec sleep 600\n\
         env.WEB_PORT=${{web.port}}\n\
         \n\
         [web]\n\
         run={LOSES_ITS_FIRST_PORT}\n\
         port=auto\n\
         env.PORT=${{web.port}}\n\
         post-start=echo $PORT > ready\n"
    ));
    let mut dev = tokio::process::Command::new(env!("CARGO_BIN_EXE_eph"))
        .args(["dev", "web"])
        .current_dir(ws.path())
        .env_remove("PORT")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn eph dev");

    // post-start hooks run last, once every service has settled.
    for _ in 0..150 {
        if !lines(&ws, "ready").is_empty() || dev.try_wait().expect("poll eph dev").is_some() {
            break;
        }
        sleep(Duration::from_millis(200)).await;
    }
    let live = lines(&ws, "ready");
    let given = lines(&ws, "worker.log");

    let pid = dev.id().expect("eph dev should still be running") as libc::pid_t;
    // SAFETY: kill takes plain integers and has no memory-safety preconditions.
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
    let status = tokio::time::timeout(Duration::from_secs(20), dev.wait())
        .await
        .expect("eph dev should stop promptly")
        .expect("wait for eph dev");
    assert!(status.success());

    assert_eq!(given.len(), 2, "the worker should restart exactly once");
    assert_ne!(
        given[0], given[1],
        "the relaunch should have moved the port"
    );
    assert_eq!(
        given.last(),
        live.last(),
        "the worker should end up current"
    );
}
