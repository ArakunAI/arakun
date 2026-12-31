//! What a command sends the running app over the control socket, and what comes back.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Request {
    pub cmd: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Where the command ran; picks the environment it acts on.
    pub cwd: PathBuf,
    /// Show the result in the pane beside the active tab.
    #[serde(default)]
    pub side: bool,
    /// For `cmd` "action": which action, typed, so its arguments keep their names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<ActionRequest>,
    /// Whether the request came in on the sandbox socket. The listener sets it
    /// after parsing, so a client can't claim otherwise.
    #[serde(skip)]
    pub sandboxed: bool,
    /// From a bot's session, the variables that hold it to what the bot may
    /// do (`bots::gate::carried`), for what the window starts in its name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<(String, String)>,
}

/// One of the app's actions to run, as `arakun action` sends it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ActionRequest {
    pub name: String,
    /// `--<name> <value>` pairs, in the order given.
    #[serde(default)]
    pub args: Vec<(String, String)>,
    /// The environment to act on, by its folder or its `project/env` label;
    /// else the one `cwd` is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Reply {
    pub ok: bool,
    #[serde(default)]
    pub message: String,
    /// A stable reason for scripts and agents, such as `needs-approval`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Boxed, as many functions return a `Reply` as their error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Box<serde_json::Value>>,
}

impl Reply {
    pub fn ok(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            code: None,
            data: None,
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            code: None,
            data: None,
        }
    }
}
