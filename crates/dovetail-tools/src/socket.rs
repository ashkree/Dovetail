//! Messages on the app's unix socket (`$XDG_RUNTIME_DIR/dovetail/<project-id>.sock`).
//!
//! Clients are `dovetail add`, the per-session `dovetail mcp` bridges, and a second screen that
//! joins ([`SocketRequestBody::Attach`]). Framing is NDJSON: one
//! [`SocketRequest`] per line from the client, one [`SocketResponse`] per line back, matched on
//! `id`. Responses may arrive out of order, since a slow tool call must not
//! stop other requests on the same connection.

use dovetail_api::agent::AgentId;
use dovetail_api::task::{NewTask, TaskId};
use serde::{Deserialize, Serialize};

use crate::Tool;

/// One request from a socket client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocketRequest {
    /// Chosen by the client, unique per connection; echoed in the response.
    pub id: u64,
    /// What is asked.
    pub body: SocketRequestBody,
}

/// What a socket client asks for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum SocketRequestBody {
    /// `dovetail add`: create a task from a parsed quick-capture line.
    AddTask {
        /// The task.
        task: NewTask,
    },
    /// `dovetail upgrade` asks, before it builds, whether this app could take the build.
    CanUpgrade,
    /// `dovetail upgrade` built a new binary into the staging folder: raise "Upgrade ready"
    /// (ADR 0014).
    StagedUpgrade,
    /// Become a screen on this core (ADR 0039). After [`SocketResponseBody::Attached`] the
    /// connection carries `ServerMsg` lines out and `Command` lines in, until either side closes.
    Attach {
        /// The client's `dovetail_api::BUILD`; it must be the core's.
        build: String,
    },
    /// An MCP `tools/call` forwarded by a session's bridge.
    ToolCall {
        /// The calling session, from the bridge's `DOVETAIL_AGENT_ID`.
        agent: AgentId,
        /// `params._meta["claudecode/toolUseId"]`, matched to the stream's `parent_tool_use_id`
        /// to attribute subagent calls (spike S3).
        tool_use_id: Option<String>,
        /// The tool and its arguments, parsed and validated by the bridge.
        call: Tool,
        /// The name the session called, when it was a deprecated alias (ADR 0016): the app logs
        /// it and adds a note naming the new tool to the result.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        called_as: Option<String>,
    },
}

/// One response to a [`SocketRequest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocketResponse {
    /// The request's `id`.
    pub id: u64,
    /// The outcome.
    pub body: SocketResponseBody,
}

/// The outcome of a socket request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum SocketResponseBody {
    /// The task was created.
    TaskAdded {
        /// Its id.
        id: TaskId,
    },
    /// The app can take a staged upgrade.
    CanUpgrade,
    /// The app took the staged upgrade and shows "Upgrade ready" in Needs you.
    UpgradeStaged,
    /// A tool call finished; the bridge turns this into an MCP `CallToolResult`.
    ToolResult {
        /// Text content returned to the agent.
        text: String,
        /// Sets `isError` on the MCP result.
        is_error: bool,
    },
    /// The connection is a screen now; `Hello` and the snapshot follow.
    Attached,
    /// The core was built with other messages, so this client cannot join it.
    OtherBuild,
    /// The core is ending: nothing can join any more, and its socket goes with it.
    Ending,
    /// The request could not be handled at all.
    Error {
        /// What went wrong.
        message: String,
    },
}
