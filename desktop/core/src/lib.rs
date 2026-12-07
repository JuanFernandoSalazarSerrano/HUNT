//! HUNT terminal core: everything the old Python server did (sessions, wizard, scope, hunt list, findings,
//! HITL decisions, jobs, agents, REQ, sketches, change feed), with no UI and no network listener.
//! The desktop window and the `hunt-api` CLI both call [`router::api`].
//!
//! Workspace rules kept: scope decisions come from scope-check.py (through bridge.py), STOP halts jobs,
//! agents are launched only on an explicit confirmed request, secrets are never served.

pub mod agents;
pub mod ask;
pub mod data;
pub mod events;
pub mod helm;
pub mod hitl;
pub mod jobs;
pub mod paths;
pub mod pipes;
pub mod programfile;
pub mod proxies;
pub mod router;
pub mod sessions;
pub mod teach;
pub mod util;

pub use router::api;

/// An error with the HTTP status the Python server used, so the screens show the same messages.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ApiError {
    pub status: u16,
    pub detail: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.status, self.detail)
    }
}

pub type R<T> = Result<T, ApiError>;

pub fn fail(status: u16, detail: impl Into<String>) -> ApiError {
    ApiError { status, detail: detail.into() }
}

pub fn err<T>(status: u16, detail: impl Into<String>) -> R<T> {
    Err(fail(status, detail))
}

/// io / parse failures that Python would have turned into a 500.
pub trait Or500<T> {
    fn or500(self) -> R<T>;
}

impl<T, E: std::fmt::Display> Or500<T> for Result<T, E> {
    fn or500(self) -> R<T> {
        self.map_err(|e| fail(500, format!("internal error: {e}")))
    }
}
