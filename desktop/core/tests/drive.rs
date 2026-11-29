//! Parity driver (not a normal test): replays a JSON script of API calls against the core and writes the
//! results. Only runs when asked:  HUNT_DRIVE=steps.json HUNT_DRIVE_OUT=out.json cargo test --test drive -- --ignored
//! Point HUNT_ROOT / HUNTS_DIR at a scratch copy of the workspace: the steps change files.

use serde_json::{json, Value};

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn drive() {
    let steps: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(std::env::var("HUNT_DRIVE").unwrap()).unwrap()).unwrap();
    let mut out = Vec::new();
    let mut last_job = String::new();
    for s in steps {
        if let Some(secs) = s.get("sleep").and_then(Value::as_f64) {
            tokio::time::sleep(std::time::Duration::from_secs_f64(secs)).await;
            out.push(json!({"sleep": secs}));
            continue;
        }
        if s.get("wait_job").is_some() {
            let mut lines = Vec::new();
            let mut end = Value::Null;
            hunt_core::jobs::stream(&last_job, 0, |m| {
                match m {
                    hunt_core::jobs::StreamMsg::Line(_, l) => lines.push(l),
                    hunt_core::jobs::StreamMsg::End(j) => end = j,
                    hunt_core::jobs::StreamMsg::Gone => end = json!("gone"),
                }
                true
            })
            .await;
            out.push(json!({"lines": lines, "end": end}));
            continue;
        }
        let m = s["m"].as_str().unwrap();
        let p = s["p"].as_str().unwrap();
        let b = s.get("b").cloned().unwrap_or(Value::Null);
        let r = match hunt_core::api(m, p, b).await {
            Ok(v) => {
                if let Some(id) = v.get("id").or_else(|| v.get("job").and_then(|j| j.get("id"))).and_then(Value::as_str) {
                    last_job = id.to_string();
                }
                json!({"status": 200, "body": v})
            }
            Err(e) => json!({"status": e.status, "body": {"detail": e.detail}}),
        };
        out.push(r);
    }
    std::fs::write(std::env::var("HUNT_DRIVE_OUT").unwrap(), serde_json::to_string_pretty(&out).unwrap()).unwrap();
}
