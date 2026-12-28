//! The app's unix socket server: serves `dovetail add`, the `dovetail mcp` bridges and screens that
//! join (see `dovetail_tools::socket`).
//!
//! Framing is NDJSON. Each request runs on its own task and its response goes out when it is
//! ready, so a held `core_ask_user` never blocks other requests on the same connection. The core
//! implements [`SocketHandler`] by handing each request to its loop, so tool handlers see the
//! core's state.

use std::future::Future;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener as StdListener, UnixStream as StdStream};
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use dovetail_api::agents::agent::AgentId;
use dovetail_api::tracking::task::{NewTask, TaskId};
use dovetail_api::{Command, CoreLink, ServerMsg};
use dovetail_tools::{
    SocketRequest, SocketRequestBody, SocketResponse, SocketResponseBody, Tool, deprecated_alias,
    deprecation_note,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::engine::screens::{Join, ScreenId};

/// A boxed future, so handlers can be trait objects without extra crates.
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// One MCP `tools/call` forwarded by a session's bridge.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    /// The calling session.
    pub agent: AgentId,
    /// The call's tool-use id, for attributing subagent calls.
    pub tool_use_id: Option<String>,
    /// The tool and its arguments.
    pub call: Tool,
}

/// Why a socket request could not be handled.
#[derive(Debug, thiserror::Error)]
pub enum HandlerError {
    /// The core is shutting down.
    #[error("Dovetail is shutting down")]
    ShuttingDown,
    /// The folder is not a project yet, so there is nowhere to put a task (ADR 0005).
    #[error("this folder is not a Dovetail project yet; run `:project add` in the app")]
    NotRegistered,
    /// Storage failed.
    #[error(transparent)]
    Db(#[from] crate::storage::DbError),
    /// The app cannot take the staged upgrade; the text says why.
    #[error("{0}")]
    Refused(String),
}

/// The lines waiting to go out on one connection.
#[derive(Clone)]
pub(crate) struct Outbox {
    lines: mpsc::UnboundedSender<String>,
    /// Bytes pushed and not written yet.
    waiting: Arc<AtomicUsize>,
}

impl Outbox {
    /// Starts writing to `write`. The task ends when every outbox is dropped or the other side
    /// has gone.
    fn start(mut write: OwnedWriteHalf) -> (Self, JoinHandle<()>) {
        let (lines, mut queue) = mpsc::unbounded_channel::<String>();
        let waiting = Arc::new(AtomicUsize::new(0));
        let written = waiting.clone();
        let writer = tokio::spawn(async move {
            while let Some(line) = queue.recv().await {
                if write.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                written.fetch_sub(line.len(), Ordering::Relaxed);
            }
        });
        (Self { lines, waiting }, writer)
    }

    /// Queues one line. `false` when the other side has gone.
    pub(crate) fn push(&self, mut line: String) -> bool {
        line.push('\n');
        self.waiting.fetch_add(line.len(), Ordering::Relaxed);
        self.lines.send(line).is_ok()
    }

    /// How many bytes wait to be written.
    pub(crate) fn waiting(&self) -> usize {
        self.waiting.load(Ordering::Relaxed)
    }

    fn respond(&self, id: u64, body: SocketResponseBody) {
        if let Some(line) = response_line(id, body) {
            self.push(line);
        }
    }
}

fn response_line(id: u64, body: SocketResponseBody) -> Option<String> {
    serde_json::to_string(&SocketResponse { id, body }).ok()
}

/// What the socket server asks of the core.
pub(crate) trait SocketHandler: Send + Sync + 'static {
    /// Creates a task from `dovetail add`.
    fn add_task(&self, task: NewTask) -> BoxFuture<Result<TaskId, HandlerError>>;
    /// Whether this app could take a build of `dovetail upgrade`.
    fn can_upgrade(&self) -> BoxFuture<Result<(), HandlerError>>;
    /// Takes the build `dovetail upgrade` staged: raises "Upgrade ready" (ADR 0014).
    fn staged_upgrade(&self) -> BoxFuture<Result<(), HandlerError>>;
    /// Answers a forwarded tool call.
    fn tool_call(&self, call: ToolCall) -> BoxFuture<SocketResponseBody>;
    /// Hands over a connection that becomes a screen; `join.reply` answers.
    fn join(&self, join: Join);
    /// A command from a joined screen.
    fn command(&self, from: ScreenId, command: Command);
    /// A joined screen's connection ended.
    fn leave(&self, screen: ScreenId);
}

/// Errors starting the socket server.
#[derive(Debug, thiserror::Error)]
pub enum SocketError {
    /// Another Dovetail already listens on this socket.
    #[error("another Dovetail is already running for this project ({0})")]
    AlreadyRunning(std::path::PathBuf),
    /// The socket could not be created.
    #[error("socket {path}: {source}")]
    Io {
        /// The socket path.
        path: std::path::PathBuf,
        /// The cause.
        source: std::io::Error,
    },
}

/// Takes every other user's rights to `dir` away, if they have any.
fn make_private(dir: &Path) -> std::io::Result<()> {
    let mode = std::fs::metadata(dir)?.permissions().mode();
    if mode & 0o077 == 0 {
        return Ok(());
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// Makes the sockets' folder, for this user only.
pub(crate) fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    // On macOS the folder also holds launch files (`Paths::run_dir`), which may have made it
    // first, open to others.
    if cfg!(target_os = "macos") {
        make_private(dir)?;
    }
    Ok(())
}

/// Takes the lock file at `path`, waiting for whoever has it. Dropping the file lets go; so does a
/// crash.
pub(crate) fn lock_file(path: &Path) -> std::io::Result<std::fs::File> {
    let file = std::fs::File::create(path)?;
    file.lock()?;
    Ok(file)
}

/// Binds the socket at `path` (mode 0600, parent directory 0700). A stale socket file left by a
/// crashed run is removed; a live one means another app runs, which is an error.
pub fn bind(path: &Path) -> Result<StdListener, SocketError> {
    let io = |source| SocketError::Io {
        path: path.to_owned(),
        source,
    };
    if let Some(dir) = path.parent() {
        private_dir(dir).map_err(io)?;
    }
    // Two apps starting at once: without this, one could take the other's new socket, not listening
    // yet, for a stale one and remove it.
    let _binding = lock_file(&path.with_file_name("bind.lock")).map_err(io)?;
    if path.exists() {
        if StdStream::connect(path).is_ok() {
            return Err(SocketError::AlreadyRunning(path.to_owned()));
        }
        std::fs::remove_file(path).map_err(io)?;
    }
    let listener = StdListener::bind(path).map_err(io)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(io)?;
    listener.set_nonblocking(true).map_err(io)?;
    Ok(listener)
}

/// Accepts connections until the task is dropped. Call inside the tokio runtime.
pub(crate) async fn serve(
    listener: StdListener,
    handler: Arc<dyn SocketHandler>,
) -> std::io::Result<()> {
    let listener = UnixListener::from_std(listener)?;
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(connection(stream, handler.clone()));
    }
}

async fn connection(stream: UnixStream, handler: Arc<dyn SocketHandler>) {
    let (read, write) = stream.into_split();
    let (out, writer) = Outbox::start(write);
    let mut lines = AsyncBufReader::new(read).lines();
    loop {
        let line = match lines.next_line().await {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(e) => {
                tracing::debug!("socket read failed: {e}");
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let request: SocketRequest = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(e) => {
                tracing::warn!("bad socket request: {e}");
                out.respond(
                    0,
                    SocketResponseBody::Error {
                        message: format!("{BAD_REQUEST}: {e}"),
                    },
                );
                continue;
            }
        };
        if let SocketRequestBody::Attach { build } = &request.body {
            if build != dovetail_api::BUILD {
                out.respond(request.id, SocketResponseBody::OtherBuild);
                continue;
            }
            return screen(request.id, lines, out, writer, &*handler).await;
        }
        let handler = handler.clone();
        let out = out.clone();
        tokio::spawn(async move {
            let body = match request.body {
                // Taken above: the connection stops being one for requests.
                SocketRequestBody::Attach { .. } => return,
                SocketRequestBody::AddTask { task } => match handler.add_task(task).await {
                    Ok(id) => SocketResponseBody::TaskAdded { id },
                    Err(e) => SocketResponseBody::Error {
                        message: e.to_string(),
                    },
                },
                SocketRequestBody::CanUpgrade => match handler.can_upgrade().await {
                    Ok(()) => SocketResponseBody::CanUpgrade,
                    Err(e) => SocketResponseBody::Error {
                        message: e.to_string(),
                    },
                },
                SocketRequestBody::StagedUpgrade => match handler.staged_upgrade().await {
                    Ok(()) => SocketResponseBody::UpgradeStaged,
                    Err(e) => SocketResponseBody::Error {
                        message: e.to_string(),
                    },
                },
                SocketRequestBody::ToolCall {
                    agent,
                    tool_use_id,
                    call,
                    called_as,
                } => {
                    let alias = called_as.as_deref().and_then(deprecated_alias);
                    if let (Some(spec), Some(old)) = (alias, &called_as) {
                        tracing::warn!(
                            agent = %agent.0,
                            "deprecated tool name `{old}` called; it is `{}` now (ADR 0016)",
                            spec.name
                        );
                    }
                    let body = handler
                        .tool_call(ToolCall {
                            agent,
                            tool_use_id,
                            call,
                        })
                        .await;
                    match alias {
                        Some(spec) => with_note(body, &deprecation_note(spec)),
                        None => body,
                    }
                }
            };
            // The client may have gone; nothing to do then.
            out.respond(request.id, body);
        });
    }
}

/// How the reply to a line that is no request starts. A core from before screens could join
/// answers [`SocketRequestBody::Attach`] with it.
pub(crate) const BAD_REQUEST: &str = "bad request";

/// A connection that joined as a screen: the core writes to `out`, commands come in. Ends when
/// the other side closes, or when the core drops the screen.
async fn screen(
    request: u64,
    mut lines: tokio::io::Lines<AsyncBufReader<OwnedReadHalf>>,
    out: Outbox,
    writer: JoinHandle<()>,
    handler: &dyn SocketHandler,
) {
    let Some(welcome) = response_line(request, SocketResponseBody::Attached) else {
        return;
    };
    let (open, mut dropped) = oneshot::channel();
    let (reply, answer) = oneshot::channel();
    handler.join(Join {
        out: out.clone(),
        welcome,
        open,
        reply,
    });
    let Ok(Ok(id)) = answer.await else {
        out.respond(request, SocketResponseBody::Ending);
        // The writer ends once the line is out.
        drop(out);
        let _ = writer.await;
        return;
    };
    drop(out);
    loop {
        let line = tokio::select! {
            line = lines.next_line() => line,
            _ = &mut dropped => break,
        };
        let Ok(Some(line)) = line else { break };
        match serde_json::from_str(&line) {
            Ok(command) => handler.command(id, command),
            Err(e) => tracing::warn!("a joined screen sent no command: {e}"),
        }
    }
    handler.leave(id);
    // It may be stuck on a screen that stopped reading.
    writer.abort();
}

/// Adds `note` as the last line of a tool result; other replies are left alone.
fn with_note(body: SocketResponseBody, note: &str) -> SocketResponseBody {
    match body {
        SocketResponseBody::ToolResult { text, is_error } => SocketResponseBody::ToolResult {
            text: format!("{text}\n{note}"),
            is_error,
        },
        other => other,
    }
}

/// Sends one request to a running app and returns its reply. `Ok(None)` means no app listens on
/// `path`; an `Error` reply becomes an `Err`. Blocking; for the binary's short-lived subcommands.
fn round_trip(path: &Path, body: SocketRequestBody) -> std::io::Result<Option<SocketResponseBody>> {
    use std::io::ErrorKind;
    let stream = match StdStream::connect(path) {
        Ok(stream) => stream,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let request = SocketRequest { id: 1, body };
    write_line(&stream, &request)?;
    let mut reply = String::new();
    BufReader::new(&stream).read_line(&mut reply)?;
    let response: SocketResponse = serde_json::from_str(&reply).map_err(std::io::Error::other)?;
    match response.body {
        SocketResponseBody::Error { message } => Err(std::io::Error::other(message)),
        body => Ok(Some(body)),
    }
}

/// Sends `dovetail add`'s task to a running app. `Ok(None)` means no app listens on `path`.
/// Blocking; for the binary's short-lived subcommands.
pub fn try_add_task(path: &Path, task: NewTask) -> std::io::Result<Option<TaskId>> {
    match round_trip(path, SocketRequestBody::AddTask { task })? {
        None => Ok(None),
        Some(SocketResponseBody::TaskAdded { id }) => Ok(Some(id)),
        Some(other) => Err(std::io::Error::other(format!(
            "unexpected reply: {other:?}"
        ))),
    }
}

/// Asks a running app whether it could take a build of `dovetail upgrade`, so that a refusal
/// comes before the build. An error is its reason. An app from before this question passes: it
/// says so after the build.
pub fn check_upgrade(path: &Path) -> std::io::Result<()> {
    match round_trip(path, SocketRequestBody::CanUpgrade) {
        Err(e) if e.to_string().starts_with(BAD_REQUEST) => Ok(()),
        reply => reply.map(|_| ()),
    }
}

/// Hands the build `dovetail upgrade` staged to a running app. `Ok(false)` means no app listens
/// on `path`; an app that refuses (it is a dev build, say) is an error with its reason.
pub fn try_staged_upgrade(path: &Path) -> std::io::Result<bool> {
    match round_trip(path, SocketRequestBody::StagedUpgrade)? {
        None => Ok(false),
        Some(SocketResponseBody::UpgradeStaged) => Ok(true),
        Some(other) => Err(std::io::Error::other(format!(
            "unexpected reply: {other:?}"
        ))),
    }
}

/// How long a core may take to answer a screen that joins: one that is starting loads its state
/// first.
const JOIN_WAIT: Duration = Duration::from_secs(20);

/// Why a screen could not join a core.
#[derive(Debug, thiserror::Error)]
pub enum AttachError {
    /// Nothing listens on the socket, or its core is ending: start one.
    #[error("no Dovetail has this open")]
    NotRunning,
    /// The core speaks other messages.
    #[error(
        "This is open in another version of Dovetail. Close Dovetail here and there, then open both \
         again."
    )]
    OtherBuild,
    /// The core did not answer in time.
    #[error("The Dovetail that has this open does not answer. Close it, then try again.")]
    NoAnswer,
    /// The connection failed.
    #[error("joining the Dovetail that has this open: {0}")]
    Io(#[from] std::io::Error),
}

/// Joins the core that listens on `socket` as one more screen (ADR 0039). The link works like the
/// one from [`spawn`](crate::spawn), with two differences: some commands are refused with
/// `CommandFailed`, because the terminal and the choice of project belong to the app that started
/// the core; and `messages` ends when that core does, or when this screen stopped reading for too
/// long. Dropping the link leaves; nothing ends for it. Blocks until the core answers.
pub fn attach(socket: &Path) -> Result<CoreLink, AttachError> {
    use std::io::ErrorKind;
    let gone = |e: &std::io::Error| {
        matches!(
            e.kind(),
            ErrorKind::NotFound
                | ErrorKind::ConnectionRefused
                | ErrorKind::ConnectionReset
                | ErrorKind::BrokenPipe
                // What macOS says when a timeout is set on a socket whose other side has closed.
                | ErrorKind::InvalidInput
        )
    };
    let failed = |e: std::io::Error| match e.kind() {
        _ if gone(&e) => AttachError::NotRunning,
        ErrorKind::WouldBlock | ErrorKind::TimedOut => AttachError::NoAnswer,
        _ => AttachError::Io(e),
    };
    let stream = StdStream::connect(socket).map_err(failed)?;
    stream.set_read_timeout(Some(JOIN_WAIT)).map_err(failed)?;
    let body = SocketRequestBody::Attach {
        build: dovetail_api::BUILD.into(),
    };
    write_line(&stream, &SocketRequest { id: 1, body }).map_err(failed)?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut reply = String::new();
    if reader.read_line(&mut reply).map_err(failed)? == 0 {
        return Err(AttachError::NotRunning);
    }
    // An answer this build cannot read comes from another one.
    let Ok(response) = serde_json::from_str::<SocketResponse>(&reply) else {
        return Err(AttachError::OtherBuild);
    };
    match response.body {
        SocketResponseBody::Attached => {}
        SocketResponseBody::Ending => return Err(AttachError::NotRunning),
        SocketResponseBody::OtherBuild => return Err(AttachError::OtherBuild),
        // From before screens could join.
        SocketResponseBody::Error { message } if message.starts_with(BAD_REQUEST) => {
            return Err(AttachError::OtherBuild);
        }
        other => return Err(std::io::Error::other(format!("unexpected reply: {other:?}")).into()),
    }
    stream.set_read_timeout(None).map_err(failed)?;

    let (command_tx, command_rx) = std::sync::mpsc::channel::<Command>();
    let (message_tx, message_rx) = std::sync::mpsc::channel::<ServerMsg>();
    let writer = stream.try_clone()?;
    std::thread::Builder::new()
        .name("dovetail-join-out".into())
        .spawn(move || {
            for command in command_rx {
                if write_line(&writer, &command).is_err() {
                    break;
                }
            }
            // The link was dropped, or the core has ended: either way the other thread ends too.
            let _ = writer.shutdown(std::net::Shutdown::Both);
        })?;
    std::thread::Builder::new()
        .name("dovetail-join-in".into())
        .spawn(move || {
            for line in reader.lines() {
                let Ok(line) = line else { break };
                match serde_json::from_str(&line) {
                    Ok(message) => {
                        if message_tx.send(message).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        tracing::error!("the core sent a message that does not read: {e}");
                        break;
                    }
                }
            }
            let _ = stream.shutdown(std::net::Shutdown::Both);
        })?;
    Ok(CoreLink {
        commands: command_tx,
        messages: message_rx,
    })
}

fn write_line(mut stream: &StdStream, value: &impl serde::Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).map_err(std::io::Error::other)?;
    line.push('\n');
    stream.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_open_to_others_is_made_private() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mode = || {
            let meta = std::fs::metadata(dir.path()).expect("metadata");
            meta.permissions().mode() & 0o777
        };
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).expect("open");
        make_private(dir.path()).expect("private");
        assert_eq!(mode(), 0o700);
        make_private(dir.path()).expect("again");
        assert_eq!(mode(), 0o700);
    }
}
