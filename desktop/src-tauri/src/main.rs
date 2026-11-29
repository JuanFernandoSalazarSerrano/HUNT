//! HUNT desktop window. The React screens from 80-terminal/frontend are drawn by the system web engine
//! (WebKitGTK) inside this window and talk to hunt-core through three commands. No HTTP server, no port.

use hunt_core::jobs::StreamMsg;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::{Emitter, Manager, State};
use tokio::sync::oneshot;

#[derive(Default)]
struct Streams {
    next: Mutex<u64>,
    open: Mutex<HashMap<u64, oneshot::Sender<()>>>,
}

type Shared = Arc<Streams>;

/// Closing the window ends the core, and with it the only thing watching the jobs. So a close while jobs or
/// HUNT-started proxies (PRXY) run is held and the screens ask first ("close-requested"). `asked`: when that question went out;
/// `seen`: the screens confirmed they're showing it. If they never confirm (screens broken), a second close goes through.
#[derive(Default)]
struct Closing {
    asked: Mutex<Option<std::time::Instant>>,
    seen: AtomicBool,
    quitting: AtomicBool,
}

#[tauri::command]
fn close_seen(c: State<'_, Arc<Closing>>) {
    c.seen.store(true, Ordering::SeqCst);
}

/// The answer to "close with jobs / proxies running?": stop every job the way STOP does and every proxy HUNT
/// started (stop signal, SIGKILL 5 s later), wait until each has ended and written its record, then close.
/// Proxies started outside HUNT are never touched.
#[tauri::command]
async fn quit(app: tauri::AppHandle, c: State<'_, Arc<Closing>>) -> Result<(), ()> {
    c.quitting.store(true, Ordering::SeqCst);
    stop_jobs_then_exit(app).await;
    Ok(())
}

async fn stop_jobs_then_exit(app: tauri::AppHandle) {
    hunt_core::jobs::kill_all("HUNT window closed");
    hunt_core::proxies::stop_all("HUNT window closed");
    for _ in 0..80 {
        if hunt_core::jobs::running_count() == 0 && hunt_core::proxies::started_alive().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await; // let the last records land on disk
    app.exit(0);
}

fn on_close(w: &tauri::Window, api: &tauri::CloseRequestApi) {
    let c = w.state::<Arc<Closing>>();
    let n = hunt_core::jobs::running_count();
    let proxies = hunt_core::proxies::started_alive();
    if (n == 0 && proxies.is_empty()) || c.quitting.load(Ordering::SeqCst) {
        return;
    }
    api.prevent_close();
    let mut asked = c.asked.lock().unwrap_or_else(|e| e.into_inner());
    let stale = asked.is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(3));
    if stale && !c.seen.load(Ordering::SeqCst) {
        // the screens never showed the question: don't trap the person in the window
        c.quitting.store(true, Ordering::SeqCst);
        tauri::async_runtime::spawn(stop_jobs_then_exit(w.app_handle().clone()));
        return;
    }
    if asked.is_none() || stale {
        *asked = Some(std::time::Instant::now());
        c.seen.store(false, Ordering::SeqCst);
    }
    let _ = w.emit("close-requested", serde_json::json!({"jobs": n, "proxies": proxies}));
}

/// Every `api()` call of the screens: same paths, same JSON, same error statuses as the old server.
#[tauri::command]
async fn api(method: String, path: String, body: Option<Value>) -> Result<Value, hunt_core::ApiError> {
    hunt_core::api(&method, &path, body.unwrap_or(Value::Null)).await
}

/// The screens' EventSource: kind "events" (file-change feed) or "job" (one job's live output).
#[tauri::command]
fn stream_open(kind: String, job: Option<String>, since: Option<u64>, ch: Channel<Value>, st: State<'_, Shared>) -> u64 {
    let id = {
        let mut n = st.next.lock().unwrap_or_else(|e| e.into_inner());
        *n += 1;
        *n
    };
    let (tx, rx) = oneshot::channel();
    st.open.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);
    let shared = st.inner().clone();
    tauri::async_runtime::spawn(async move {
        let send = |v: Value| ch.send(v).is_ok();
        let work = async {
            if kind == "job" {
                let jid = job.unwrap_or_default();
                hunt_core::jobs::stream(&jid, since.unwrap_or(0), |m| match m {
                    StreamMsg::Line(n, l) => send(json!({"ev": "message", "id": n, "data": Value::String(l).to_string()})),
                    StreamMsg::End(j) => send(json!({"ev": "end", "data": j.to_string()})),
                    StreamMsg::Gone => send(json!({"ev": "gone", "data": "{}"})),
                })
                .await;
            } else {
                hunt_core::events::feed(|keys| send(json!({"ev": "message", "data": json!(keys).to_string()}))).await;
            }
        };
        tokio::select! {
            _ = work => {},
            _ = rx => {},
        }
        shared.open.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    });
    id
}

#[tauri::command]
fn stream_close(id: u64, st: State<'_, Shared>) {
    if let Some(tx) = st.open.lock().unwrap_or_else(|e| e.into_inner()).remove(&id) {
        let _ = tx.send(());
    }
}

/// The window only ever shows the app itself. A link to anything else opens in the system browser
/// (http/https only); everything else is refused. Target pages can never load inside HUNT.
fn nav_guard<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("hunt-nav-guard")
        .on_navigation(|webview, url| {
            let own = url.scheme() == "tauri"
                || url.host_str() == Some("tauri.localhost")
                || (cfg!(debug_assertions) && url.host_str() == Some("127.0.0.1") && url.port() == Some(5173));
            if !own && matches!(url.scheme(), "http" | "https") {
                use tauri_plugin_opener::OpenerExt;
                let _ = webview.app_handle().opener().open_url(url.as_str(), None::<&str>);
            }
            own
        })
        .build()
}

fn main() {
    // WebKitGTK's GPU compositing mode redraws the whole window every frame while anything animates (the tape
    // always does). Without a 3D driver (VMs, Xvfb) that runs on the CPU: measured 216% CPU vs 17% without it.
    // HUNT is text, so it gains nothing from compositing. HUNT_GPU=1 keeps WebKit's default. Set before any
    // thread starts (set_var is only sound then).
    if std::env::var_os("HUNT_GPU").is_none_or(|v| v != "1") && std::env::var_os("WEBKIT_DISABLE_COMPOSITING_MODE").is_none() {
        std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
    }
    // one HUNT at a time: jobs, STOP and the one-job-per-target rule live in this process
    let run = hunt_core::paths::p().term.join(".run");
    let _ = std::fs::create_dir_all(&run);
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(run.join("hunt-desktop.lock"));
    let _held = match lock {
        Ok(f) => match f.try_lock() {
            Ok(()) => f,
            Err(_) => {
                eprintln!("[hunt] HUNT is already open (another window holds 80-terminal/.run/hunt-desktop.lock)");
                std::process::exit(1);
            }
        },
        Err(e) => {
            eprintln!("[hunt] can't create the lock file in {}: {e}", run.display());
            std::process::exit(1);
        }
    };
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(nav_guard())
        .manage(Shared::default())
        .manage(Arc::new(Closing::default()))
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                on_close(w, api);
            }
        })
        .invoke_handler(tauri::generate_handler![api, stream_open, stream_close, close_seen, quit])
        .run(tauri::generate_context!())
        .expect("error while running the HUNT window");
}
