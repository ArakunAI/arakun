//! The artifact kit: the script a page loads for Arakun's looks and for
//! scenes drawn with three.js. It is built from `artifacts-kit/` and its
//! built copy is committed, so `cargo build` needs no Node.

/// Where every artifact server has the kit, and what a page writes in
/// `<script src>` to load it.
pub const PATH: &str = "/_kit/kit.js";

/// The kit itself: one classic script, safe to write into a `<script>`.
pub const SOURCE: &str = include_str!("../../../artifacts-kit/dist/kit.js");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kit_can_be_written_into_a_page() {
        assert!(SOURCE.contains("arakun"));
        // Either would end or confuse the `<script>` it is written into.
        let lower = SOURCE.to_ascii_lowercase();
        assert!(!lower.contains("</script"));
        assert!(!lower.contains("<!--"));
    }
}
