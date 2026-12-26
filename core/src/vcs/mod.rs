//! Version control for agents, on plain git: what Arakun keeps about an
//! environment's files and branches beside the git that agents and people
//! run themselves. Everything is in the repository's `.git` folder, and
//! nothing here needs a window, so a server does what the app does.
//! Decision record: `docs/adr/0013-version-control-for-agents-is-a-layer-on-plain-git.md`.

pub mod authorship;
pub mod checkpoint;
pub mod cli;
pub mod forecast;
pub mod history;
pub mod land;
pub mod note;
pub mod restore;
pub mod share;
