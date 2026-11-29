//! `hunt-api GET /api/<path>`: print what the HUNT core returns for a read-only path, as JSON.
//! Used for parity tests against the old Python server. GET ONLY: from a shell (where agents run) nothing
//! can be approved, moved, launched or stopped through this program.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 || !args[1].starts_with("/api/") {
        eprintln!("usage: hunt-api GET /api/<path>[?query]");
        std::process::exit(2);
    }
    if args[0] != "GET" {
        eprintln!("hunt-api is read-only: only GET is allowed (approvals, moves and launches happen in the HUNT window)");
        std::process::exit(2);
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
    match rt.block_on(hunt_core::api("GET", &args[1], serde_json::Value::Null)) {
        Ok(v) => println!("{v}"),
        Err(e) => {
            println!("{}", serde_json::json!({"detail": e.detail}));
            eprintln!("status {}", e.status);
            std::process::exit(1);
        }
    }
}
