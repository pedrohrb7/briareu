//! Who is calling: per-run bearer tokens and the axum layer that checks them (spec 4, 11).
//!
//! A token is issued for one agent run (a leader launch or a worker) and revoked when the run
//! ends. It lives in memory only and is never logged. The layer runs before `rmcp`: any request
//! with an `Origin` header is refused (`403`, no browser has a reason to call this endpoint), a
//! missing, malformed or unknown token is `401`, and a valid one puts the resolved
//! [`AuthContext`] in the request extensions, where the tool handlers find it. The MCP session
//! does not identify the caller: the token does, on every request.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tokio_util::sync::CancellationToken;

use crate::id::{OrchestrationId, WorkerId};

/// A token is 32 random bytes, written as hex.
const TOKEN_BYTES: usize = 32;
const TOKEN_HEX_LEN: usize = TOKEN_BYTES * 2;

/// The agent run behind a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Caller {
    /// The orchestration's leader. `run` is the leader attempt (each launch has its own token).
    Leader {
        orchestration_id: OrchestrationId,
        worker_id: WorkerId,
        run: u32,
    },
    /// A subtask worker of a leader orchestration.
    Worker {
        orchestration_id: OrchestrationId,
        worker_id: WorkerId,
    },
    /// A worker of a manual orchestration: it has no conductor to call, so its tool list is empty
    /// and its token serves the hook routes only (spec 7.2).
    ManualWorker {
        orchestration_id: OrchestrationId,
        worker_id: WorkerId,
    },
}

/// The two roles, which decide the tool list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallerRole {
    Leader,
    Worker,
    /// No MCP tools at all.
    ManualWorker,
}

impl CallerRole {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Leader => "leader",
            Self::Worker => "worker",
            Self::ManualWorker => "manual_worker",
        }
    }
}

impl Caller {
    pub(crate) fn role(&self) -> CallerRole {
        match self {
            Self::Leader { .. } => CallerRole::Leader,
            Self::Worker { .. } => CallerRole::Worker,
            Self::ManualWorker { .. } => CallerRole::ManualWorker,
        }
    }

    pub(crate) fn orchestration_id(&self) -> OrchestrationId {
        match self {
            Self::Leader {
                orchestration_id, ..
            }
            | Self::Worker {
                orchestration_id, ..
            }
            | Self::ManualWorker {
                orchestration_id, ..
            } => *orchestration_id,
        }
    }

    pub(crate) fn worker_id(&self) -> WorkerId {
        match self {
            Self::Leader { worker_id, .. }
            | Self::Worker { worker_id, .. }
            | Self::ManualWorker { worker_id, .. } => *worker_id,
        }
    }
}

/// What the layer puts in the request extensions for a valid token.
#[derive(Debug, Clone)]
pub(crate) struct AuthContext {
    pub(crate) caller: Caller,
    /// Cancelled when the token is revoked, which ends the waits of the run's calls.
    pub(crate) run_ended: CancellationToken,
}

#[derive(Debug)]
struct Entry {
    caller: Caller,
    run_ended: CancellationToken,
}

/// The tokens currently valid.
#[derive(Debug, Default)]
pub(crate) struct TokenRegistry {
    // A std mutex: it is never held across an `.await`.
    tokens: Mutex<HashMap<String, Entry>>,
}

/// The operating system could not provide random bytes, so no token can be issued.
#[derive(Debug, thiserror::Error)]
#[error("cannot generate an MCP token: {0}")]
pub(crate) struct TokenError(getrandom::Error);

impl TokenRegistry {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        // The map stays consistent whatever a panicking holder was doing, so a poisoned lock is
        // still usable.
        self.tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Issues a token for one agent run. Dropping (or [`RunToken::revoke`]-ing) it revokes it.
    pub(crate) fn issue(self: &Arc<Self>, caller: Caller) -> Result<RunToken, TokenError> {
        let mut bytes = [0u8; TOKEN_BYTES];
        getrandom::fill(&mut bytes).map_err(TokenError)?;
        let secret = hex(&bytes);
        self.lock().insert(
            secret.clone(),
            Entry {
                caller,
                run_ended: CancellationToken::new(),
            },
        );
        Ok(RunToken {
            secret,
            registry: Arc::clone(self),
        })
    }

    /// The caller behind a token, if it is still valid.
    pub(crate) fn resolve(&self, secret: &str) -> Option<AuthContext> {
        if secret.len() != TOKEN_HEX_LEN {
            return None;
        }
        self.lock().get(secret).map(|entry| AuthContext {
            caller: entry.caller,
            run_ended: entry.run_ended.clone(),
        })
    }

    fn revoke(&self, secret: &str) {
        if let Some(entry) = self.lock().remove(secret) {
            entry.run_ended.cancel();
        }
    }

    /// Revokes every token, ending every pending wait (shutdown).
    pub(crate) fn revoke_all(&self) {
        for (_, entry) in self.lock().drain() {
            entry.run_ended.cancel();
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.lock().len()
    }
}

/// The bearer token of one agent run. Revoked when dropped, so a run that ends in any way
/// (including a panic in the runner) leaves no valid token behind.
pub(crate) struct RunToken {
    secret: String,
    registry: Arc<TokenRegistry>,
}

impl RunToken {
    /// The secret to put in the agent's MCP configuration. Never log it.
    pub(crate) fn secret(&self) -> &str {
        &self.secret
    }

    /// Revokes the token now (the same as dropping it).
    pub(crate) fn revoke(self) {
        drop(self);
    }
}

impl Drop for RunToken {
    fn drop(&mut self) {
        self.registry.revoke(&self.secret);
    }
}

impl fmt::Debug for RunToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunToken")
            .field("secret", &"<redacted>")
            .finish()
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

/// The token of an `Authorization: Bearer <token>` header.
fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|token| !token.is_empty())
}

/// The axum layer: `Origin` refused, bearer token resolved. See the module docs.
pub(crate) async fn authenticate(
    State(registry): State<Arc<TokenRegistry>>,
    mut request: Request,
    next: Next,
) -> Response {
    if request.headers().contains_key(header::ORIGIN) {
        tracing::warn!("MCP request refused: it carries an Origin header");
        return (StatusCode::FORBIDDEN, "Forbidden: Origin is not accepted").into_response();
    }
    let Some(auth) = bearer_token(request.headers()).and_then(|token| registry.resolve(token))
    else {
        tracing::warn!("MCP request refused: missing or unknown bearer token");
        let mut response = (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        return response;
    };
    request.extensions_mut().insert(auth);
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leader() -> Caller {
        Caller::Leader {
            orchestration_id: OrchestrationId::new(),
            worker_id: WorkerId::new(),
            run: 1,
        }
    }

    #[test]
    fn tokens_are_64_hex_characters_and_never_repeat() {
        let registry = Arc::new(TokenRegistry::default());
        let a = registry.issue(leader()).unwrap();
        let b = registry.issue(leader()).unwrap();
        assert_eq!(a.secret().len(), 64);
        assert!(a.secret().bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a.secret(), b.secret());
    }

    #[test]
    fn a_token_resolves_to_its_caller_until_revoked() {
        let registry = Arc::new(TokenRegistry::default());
        let caller = leader();
        let token = registry.issue(caller).unwrap();
        let auth = registry.resolve(token.secret()).unwrap();
        assert_eq!(auth.caller, caller);
        assert!(!auth.run_ended.is_cancelled());

        let secret = token.secret().to_owned();
        token.revoke();

        assert!(registry.resolve(&secret).is_none());
        assert!(auth.run_ended.is_cancelled(), "pending waits must end");
        assert_eq!(registry.len(), 0);
    }

    #[test]
    fn a_manual_worker_token_resolves_to_a_caller_with_no_tools() {
        let registry = Arc::new(TokenRegistry::default());
        let caller = Caller::ManualWorker {
            orchestration_id: OrchestrationId::new(),
            worker_id: WorkerId::new(),
        };
        let token = registry.issue(caller).unwrap();

        let auth = registry.resolve(token.secret()).unwrap();

        assert_eq!(auth.caller, caller);
        assert_eq!(auth.caller.role(), CallerRole::ManualWorker);
        assert_eq!(auth.caller.role().as_str(), "manual_worker");
        assert_eq!(auth.caller.worker_id(), caller.worker_id());
        assert!(crate::mcp::tools::tools_for(CallerRole::ManualWorker).is_empty());
    }

    #[test]
    fn dropping_a_token_revokes_it() {
        let registry = Arc::new(TokenRegistry::default());
        let secret = {
            let token = registry.issue(leader()).unwrap();
            token.secret().to_owned()
        };
        assert!(registry.resolve(&secret).is_none());
    }

    #[test]
    fn unknown_and_malformed_tokens_do_not_resolve() {
        let registry = Arc::new(TokenRegistry::default());
        let _token = registry.issue(leader()).unwrap();
        assert!(registry.resolve("").is_none());
        assert!(registry.resolve("abc").is_none());
        assert!(registry.resolve(&"0".repeat(64)).is_none());
    }

    #[test]
    fn revoke_all_ends_every_run() {
        let registry = Arc::new(TokenRegistry::default());
        let a = registry.issue(leader()).unwrap();
        let ended = registry.resolve(a.secret()).unwrap().run_ended;
        registry.revoke_all();
        assert!(ended.is_cancelled());
        assert!(registry.resolve(a.secret()).is_none());
    }

    #[test]
    fn the_debug_output_hides_the_secret() {
        let registry = Arc::new(TokenRegistry::default());
        let token = registry.issue(leader()).unwrap();
        assert!(!format!("{token:?}").contains(token.secret()));
    }

    #[test]
    fn the_bearer_header_is_parsed_strictly() {
        let mut headers = HeaderMap::new();
        assert_eq!(bearer_token(&headers), None);
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer abc"),
        );
        assert_eq!(bearer_token(&headers), Some("abc"));
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("bearer abc"),
        );
        assert_eq!(bearer_token(&headers), Some("abc"));
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic abc"));
        assert_eq!(bearer_token(&headers), None);
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer "));
        assert_eq!(bearer_token(&headers), None);
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("abc"));
        assert_eq!(bearer_token(&headers), None);
    }
}
