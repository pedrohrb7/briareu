//! The MCP server leaders and workers call back into (phase 2a, spec 4).
//!
//! A Streamable HTTP endpoint inside the core: `rmcp` serves the protocol, `axum` the socket
//! and the auth layer in front of it. It binds `127.0.0.1` on an OS-chosen port and serves
//! `/mcp` for the server named `briareu`, whose tools appear to the agent as
//! `mcp__briareu__<tool>`.
//!
//! - [`auth`]: one bearer token per agent run, the [`Caller`] it resolves to, the layer that
//!   answers `401` (no or unknown token) and `403` (any `Origin`).
//! - [`hooks`]: the `/hooks/pre-tool-use` and `/hooks/post-tool-use` routes of Claude Code's
//!   HTTP hooks (spec 7.2), behind the same auth layer.
//! - [`tools`]: the per-role tool lists, input schemas and argument validation.
//! - [`progress`]: the wait for a conductor's answer, with `notifications/progress`.
//!
//! The server knows no orchestration logic. A validated call becomes a [`ToolCall`] handed to a
//! [`ToolSink`] (the conductor registry, from step 9) together with a reply channel; the
//! handler awaits the reply. Tool arguments and tokens are never logged.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "phase 2a step 8: the conductor (step 9) is the first caller"
    )
)]

pub(crate) mod auth;
pub(crate) mod hooks;
pub(crate) mod progress;
pub(crate) mod tools;

#[cfg(test)]
mod tests;

use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::middleware::{self, Next};
use axum::response::Response;
use rmcp::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ErrorData, Implementation, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{
    SessionId, SessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use self::auth::{AuthContext, Caller, RunToken, TokenError, TokenRegistry};
use self::progress::{Awaited, PeerProgress, wait_for_reply};
use self::tools::{ArgLimits, ToolReply, ToolRequest};
use crate::adapter::McpAttachment;

/// The name the server is registered under, which prefixes its tools in the agent's stream.
pub(crate) const SERVER_NAME: &str = "briareu";
/// The URL path of the endpoint.
pub(crate) const PATH: &str = "/mcp";
/// How often a waiting call gets a progress notification (spec 4: verified to reset Claude
/// Code's 300 s idle timer).
pub(crate) const DEFAULT_PROGRESS_INTERVAL: Duration = Duration::from_secs(15);
/// The largest request body: a full plan (`tasks_max` briefs of `brief_max` characters) fits.
pub(crate) const DEFAULT_MAX_BODY_BYTES: usize = 6 * 1024 * 1024;
/// How long [`McpServer::shutdown`] waits for open connections before it aborts the server.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);
/// How long a session outlives its run: the calls the run still had open answer "the run ended"
/// when its token is revoked, and that answer has to reach the agent before the session closes.
pub(crate) const DEFAULT_SESSION_CLOSE_GRACE: Duration = Duration::from_secs(5);

/// Server settings. Tests shorten `progress_interval`, `max_body_bytes` and
/// `session_close_grace`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct McpConfig {
    /// `mcp_progress_interval` of the spec: how often a waiting call gets a progress notification.
    pub(crate) progress_interval: Duration,
    pub(crate) max_body_bytes: usize,
    pub(crate) limits: ArgLimits,
    /// How long after its run ends a session is closed ([`DEFAULT_SESSION_CLOSE_GRACE`]).
    pub(crate) session_close_grace: Duration,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            progress_interval: DEFAULT_PROGRESS_INTERVAL,
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            limits: ArgLimits::default(),
            session_close_grace: DEFAULT_SESSION_CLOSE_GRACE,
        }
    }
}

/// A validated tool call on its way to the orchestration's conductor (step 9 wraps it in
/// `ConductorCommand::Tool`).
#[derive(Debug)]
pub(crate) struct ToolCall {
    pub(crate) caller: Caller,
    pub(crate) request: ToolRequest,
    /// Claude Code's id of the `tool_use` (`_meta["claudecode/toolUseId"]`), when it sent one.
    pub(crate) tool_use_id: Option<String>,
    /// Where the conductor answers. A call whose handler is gone (cancelled) has a closed channel.
    pub(crate) reply: oneshot::Sender<ToolReply>,
    /// Cancelled when the client cancels the call or the run ends, so a conductor waiting on an
    /// answer (a worker question) can close it.
    pub(crate) cancel: CancellationToken,
}

/// The orchestration has no conductor to take the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the orchestration is not active")]
pub(crate) struct NoConductor;

/// The future of [`ToolSink::deliver`].
pub(crate) type Delivery<'a> = Pin<Box<dyn Future<Output = Result<(), NoConductor>> + Send + 'a>>;

/// Where tool calls go: implemented by the conductor registry in step 9 (it finds the mailbox of
/// `call.caller.orchestration_id()` and sends `ConductorCommand::Tool`).
pub(crate) trait ToolSink: Send + Sync + 'static {
    fn deliver(&self, call: ToolCall) -> Delivery<'_>;
}

/// The header that carries the MCP session id (`rmcp`'s `HEADER_SESSION_ID`, matched without case).
const SESSION_HEADER: &str = "mcp-session-id";

/// The running server. Dropping it stops it; [`shutdown`](Self::shutdown) waits for the stop.
#[derive(Debug)]
pub(crate) struct McpServer {
    addr: SocketAddr,
    tokens: Arc<TokenRegistry>,
    sessions: Arc<LocalSessionManager>,
    stop: CancellationToken,
    task: Option<JoinHandle<()>>,
}

impl McpServer {
    /// Binds `127.0.0.1:0` and starts serving.
    pub(crate) async fn start(
        sink: Arc<dyn ToolSink>,
        hook_sink: Arc<dyn hooks::HookSink>,
        config: McpConfig,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let tokens = Arc::new(TokenRegistry::default());
        let stop = CancellationToken::new();

        let handler = Handler {
            sink,
            progress_interval: config.progress_interval,
            limits: config.limits,
        };
        // `localhost`, `127.0.0.1` and `::1` with any port: Claude Code sends `127.0.0.1:<port>`.
        let http_config = StreamableHttpServerConfig::default()
            .with_allowed_hosts(["localhost", "127.0.0.1", "::1"])
            .enforce_origin_validation()
            .with_max_request_body_bytes(config.max_body_bytes)
            .with_cancellation_token(stop.child_token());
        let sessions = Arc::new(session_manager());
        let service = StreamableHttpService::new(
            move || Ok(handler.clone()),
            Arc::clone(&sessions),
            http_config,
        );
        // Layers run outside in: the auth layer resolves the caller, then the session binding
        // sees it.
        let router = Router::new()
            .route_service(PATH, service)
            .merge(hooks::routes(hook_sink, config.max_body_bytes))
            .layer(middleware::from_fn_with_state(
                SessionBinding {
                    sessions: Arc::clone(&sessions),
                    grace: config.session_close_grace,
                },
                bind_session_to_run,
            ))
            .layer(middleware::from_fn_with_state(
                Arc::clone(&tokens),
                auth::authenticate,
            ));

        let shutdown = stop.clone();
        let task = tokio::spawn(async move {
            let served = axum::serve(listener, router)
                .with_graceful_shutdown(async move { shutdown.cancelled().await })
                .await;
            if let Err(error) = served {
                tracing::warn!(%error, "the MCP server stopped with an error");
            }
        });
        tracing::info!(%addr, "MCP server listening");
        Ok(Self {
            addr,
            tokens,
            sessions,
            stop,
            task: Some(task),
        })
    }

    pub(crate) fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// How long a session may go without a request before the server closes it.
    #[cfg(test)]
    pub(crate) fn session_idle_timeout(&self) -> Option<Duration> {
        self.sessions.session_config.keep_alive
    }

    /// Whether the server still holds a session.
    #[cfg(test)]
    pub(crate) async fn has_session(&self, id: &str) -> bool {
        self.sessions
            .has_session(&SessionId::from(id))
            .await
            .unwrap_or(false)
    }

    /// The endpoint agents connect to.
    pub(crate) fn url(&self) -> String {
        format!("http://{}{PATH}", self.addr)
    }

    /// Issues the token of one agent run. Dropping the returned token revokes it.
    pub(crate) fn issue(&self, caller: Caller) -> Result<RunToken, TokenError> {
        self.tokens.issue(caller)
    }

    /// The attachment the runner needs to launch an agent that calls this server.
    pub(crate) fn attachment(&self, token: &RunToken, config_path: PathBuf) -> McpAttachment {
        McpAttachment {
            server_name: SERVER_NAME.to_owned(),
            url: self.url(),
            bearer_token: token.secret().to_owned(),
            config_path,
        }
    }

    /// Revokes every token (ending pending waits), stops accepting connections and waits for
    /// the server task. The agents must already be stopped (spec 4: after the agents).
    pub(crate) async fn shutdown(mut self) {
        self.begin_stop();
        if let Some(mut task) = self.task.take()
            && tokio::time::timeout(SHUTDOWN_GRACE, &mut task)
                .await
                .is_err()
        {
            tracing::warn!("the MCP server did not stop in time, aborting it");
            task.abort();
        }
        tracing::info!("MCP server stopped");
    }

    fn begin_stop(&self) {
        self.tokens.revoke_all();
        self.stop.cancel();
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.begin_stop();
    }
}

/// `rmcp`'s session manager with no idle timeout. Its default closes a session after five minutes
/// without a request, but an agent keeps one session for its whole process and can be idle far
/// longer: a leader waits for the user to read its plan, a worker thinks before its next call.
/// The agent does not open a new session when its own is gone, so its tools would stop working
/// (bug 2026-11-09). A session lives as long as its run instead: [`bind_session_to_run`] closes
/// it when the run's token is revoked.
fn session_manager() -> LocalSessionManager {
    let mut manager = LocalSessionManager::default();
    manager.session_config.keep_alive = None;
    manager
}

/// What [`bind_session_to_run`] needs: the sessions, and how long one outlives its run.
#[derive(Clone)]
struct SessionBinding {
    sessions: Arc<LocalSessionManager>,
    grace: Duration,
}

/// The axum layer behind [`auth::authenticate`]: when a request opens a session (it has no
/// session id and the answer carries one), the session is closed a little after the run that
/// opened it ends, so sessions never outlive their agent and never pile up, and the run's last
/// answers still get out.
async fn bind_session_to_run(
    State(binding): State<SessionBinding>,
    request: Request,
    next: Next,
) -> Response {
    let opens_session = !request.headers().contains_key(SESSION_HEADER);
    let run_ended = request
        .extensions()
        .get::<AuthContext>()
        .map(|auth| auth.run_ended.clone());
    let response = next.run(request).await;
    let opened = response
        .headers()
        .get(SESSION_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(SessionId::from);
    if opens_session && let (Some(run_ended), Some(session)) = (run_ended, opened) {
        tokio::spawn(async move {
            run_ended.cancelled().await;
            tokio::time::sleep(binding.grace).await;
            // Already gone when the agent ended it itself (DELETE); nothing to do then.
            let _ = binding.sessions.close_session(&session).await;
        });
    }
    response
}

/// The `rmcp` handler. One instance per MCP session, all cloned from the same settings; the
/// caller comes from the request, never from the session.
#[derive(Clone)]
struct Handler {
    sink: Arc<dyn ToolSink>,
    progress_interval: Duration,
    limits: ArgLimits,
}

fn internal(message: &'static str) -> ErrorData {
    ErrorData::internal_error(message, None)
}

/// The caller the auth layer resolved for this very request.
fn auth_of(context: &RequestContext<RoleServer>) -> Result<AuthContext, ErrorData> {
    context
        .extensions
        .get::<Parts>()
        .and_then(|parts| parts.extensions.get::<AuthContext>())
        .cloned()
        // The layer sits in front of the service, so this is a wiring bug, not a client error.
        .ok_or_else(|| internal("request without an authenticated caller"))
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, env!("CARGO_PKG_VERSION")))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let auth = auth_of(&context)?;
        Ok(ListToolsResult::with_all_items(tools::tools_for(
            auth.caller.role(),
        )))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let auth = auth_of(&context)?;
        let started = Instant::now();
        let caller = auth.caller;
        let role = caller.role();
        let tool = request.name.to_string();

        let tool_request =
            match tools::parse_call(role, &request.name, request.arguments.clone(), &self.limits) {
                Ok(parsed) => parsed,
                Err(error) => {
                    log_call(&caller, &tool, started, "refused");
                    return Ok(tools::error_result(&error.message_for(role)).into());
                }
            };

        let meta = request.meta.as_ref().unwrap_or(&context.meta);
        let tool_use_id = meta
            .get("claudecode/toolUseId")
            .and_then(|value| value.as_str())
            .map(str::to_owned);
        let progress_token = meta.get_progress_token();

        let (reply, answer) = oneshot::channel();
        // Fires if this future is dropped (the connection went away) before the answer.
        let cancel = CancellationToken::new();
        let guard = cancel.clone().drop_guard();
        let call = ToolCall {
            caller,
            request: tool_request,
            tool_use_id,
            reply,
            cancel: cancel.clone(),
        };
        if let Err(error) = self.sink.deliver(call).await {
            log_call(&caller, &tool, started, "no_conductor");
            return Ok(tools::error_result(&error.to_string()).into());
        }

        let sink = PeerProgress {
            peer: context.peer.clone(),
            token: progress_token,
        };
        let waited = wait_for_reply(
            &sink,
            self.progress_interval,
            answer,
            &context.ct,
            &auth.run_ended,
        )
        .await;
        let (result, outcome) = match waited {
            Awaited::Reply(Ok(value)) => {
                guard.disarm();
                (tools::success_result(value), "ok")
            }
            Awaited::Reply(Err(refusal)) => {
                guard.disarm();
                (tools::error_result(&refusal.0), "refused")
            }
            Awaited::ClientCancelled => {
                (tools::error_result("the call was cancelled"), "cancelled")
            }
            Awaited::RunEnded => (
                tools::error_result("the run ended before an answer arrived"),
                "run_ended",
            ),
            Awaited::ConductorGone => {
                guard.disarm();
                (
                    tools::error_result("the orchestration stopped before it answered"),
                    "conductor_gone",
                )
            }
        };
        log_call(&caller, &tool, started, outcome);
        Ok(result.into())
    }
}

/// One `info` line per call: never the arguments.
fn log_call(caller: &Caller, tool: &str, started: Instant, outcome: &str) {
    tracing::info!(
        orchestration_id = %caller.orchestration_id(),
        worker_id = %caller.worker_id(),
        role = caller.role().as_str(),
        tool,
        outcome,
        duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "MCP tool call"
    );
}
