//! Bots: agents with a name, a soul, a Home Chat and their own items and
//! automations. This module is what a bot is on disk, so the window, the
//! `arakun bot` command and later a server can all read and change the same
//! files. Running a bot is the shell's job.
//! What each command does is in `docs/cli.md`.

pub mod aside;
pub mod automation;
mod automation_cli;
pub mod autonomy;
pub mod cli;
pub mod cron;
pub mod event;
pub mod folder;
pub mod gate;
mod gh;
pub mod group;
mod group_cli;
pub mod held;
pub mod item;
pub mod linear;
pub mod look;
mod mcp;
pub mod memory;
pub mod own_tools;
pub mod picture;
pub mod record;
pub mod remote;
pub mod service;
pub mod session;
pub mod store;
pub mod talk;
pub mod template;
pub mod watch;

pub use automation::{Automation, Automations};
pub use autonomy::Autonomy;
pub use folder::{Folder, Folders};
pub use group::{Group, Groups};
pub use item::{Item, Items, Status};
pub use record::Bot;
