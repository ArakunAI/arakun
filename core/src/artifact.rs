//! What makes a file an artifact: an HTML page in the `artifacts/` folder of
//! an environment. The app's Artifacts tab shows these pages; the chat offers
//! to open one when an agent writes it.

use std::path::{Component, Path};

/// The folder of an environment that holds its artifacts.
pub const DIR: &str = "artifacts";

/// Whether `file` is a page of `env`'s `artifacts/` folder: a visible
/// `.html` file right in it, as the Artifacts tab lists them. The file need
/// not exist yet.
pub fn is_page(env: &Path, file: &Path) -> bool {
    let Ok(rel) = file.strip_prefix(env.join(DIR)) else {
        return false;
    };
    let mut parts = rel.components();
    let (Some(Component::Normal(name)), None) = (parts.next(), parts.next()) else {
        return false;
    };
    let name = Path::new(name);
    !name.to_string_lossy().starts_with('.')
        && name
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_html_in_the_folder_is_a_page() {
        let env = Path::new("/p/env");
        assert!(is_page(env, Path::new("/p/env/artifacts/flow.html")));
        assert!(is_page(env, Path::new("/p/env/artifacts/Slides.HTML")));
        for file in [
            "/p/env/flow.html",
            "/p/env/artifacts/data.json",
            "/p/env/artifacts",
            "/p/env/artifacts/../flow.html",
            "/p/env/artifacts/.draft.html",
            "/p/env/artifacts/deck/slides.html",
            "/p/other/artifacts/flow.html",
        ] {
            assert!(!is_page(env, Path::new(file)), "{file}");
        }
    }
}
