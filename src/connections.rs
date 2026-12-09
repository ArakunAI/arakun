//! The connections the app has: core's, then the ones whose code is in
//! `src/`. Settings, onboarding and the rail list these.

use crate::connection::{self, Registry};

pub fn registry() -> Registry {
    connection::registry()
}
