//! How much disk a folder takes, for saying what a cleanup frees.

use std::path::Path;

/// Bytes the files under `dir` take on disk. A link is counted as a link and
/// never followed, so a folder linked into an environment is not counted
/// twice. What can't be read counts as nothing. Slow on a big folder: call
/// it off the main thread.
pub fn on_disk(dir: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return 0;
    };
    if !meta.is_dir() {
        return file_bytes(&meta);
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| on_disk(&e.path()))
        .fold(file_bytes(&meta), u64::saturating_add)
}

/// The blocks a file holds, which is what removing it gives back: a sparse
/// file takes less than its length, a small one a whole block.
#[cfg(unix)]
fn file_bytes(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    meta.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
fn file_bytes(meta: &std::fs::Metadata) -> u64 {
    meta.len()
}

/// "9.6 GB", "850 MB", "12 KB". A gigabyte is 1000 megabytes, as the system's
/// own disk pages count on macOS and most of Linux.
pub fn label(bytes: u64) -> String {
    match bytes {
        0..=999_000 => format!("{} KB", bytes.div_ceil(1000)),
        999_001..999_500_000 => format!("{:.0} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_reads_in_the_unit_that_fits() {
        assert_eq!(label(0), "0 KB");
        assert_eq!(label(1), "1 KB");
        assert_eq!(label(12_000), "12 KB");
        assert_eq!(label(999_001), "1 MB");
        assert_eq!(label(850_000_000), "850 MB");
        assert_eq!(label(999_999_999), "1.0 GB");
        assert_eq!(label(9_649_000_000), "9.6 GB");
        assert_eq!(label(128_000_000_000), "128.0 GB");
    }

    #[test]
    fn counts_files_in_folders_and_never_follows_a_link() {
        let dir = std::env::temp_dir().join(format!("arakun-cleanup-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let big = dir.join("outside");
        std::fs::create_dir_all(&big).unwrap();
        std::fs::write(big.join("blob"), vec![1u8; 1 << 20]).unwrap();
        let env = dir.join("env");
        std::fs::create_dir_all(env.join("target/debug")).unwrap();
        std::fs::write(env.join("target/debug/bin"), vec![1u8; 200_000]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&big, env.join("linked")).unwrap();
        let size = on_disk(&env);
        assert!(size >= 200_000, "{size}");
        assert!(size < 1 << 20, "the link's target is not counted: {size}");
        assert_eq!(on_disk(&dir.join("missing")), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
