//! `port=auto` services that really listen on their port.
//!
//! A fixture that only sleeps leaves its port free, which hides every bug that
//! depends on the service's own process holding it (issue #196).

use crate::common::{TestWorkspace, extract_port};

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
    std::fs::read_to_string(ws.path().join("starts.log"))
        .expect("the app records its starts")
        .lines()
        .count()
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
