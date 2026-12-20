//! The columns the commands print, and the sizes and coordinates in them.

/// Rows as columns two spaces apart; the last column is not padded.
pub(super) fn table(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut width = vec![0; cols];
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            width[i] = width[i].max(c.chars().count());
        }
    }
    let mut out = String::new();
    for r in rows {
        let mut line = String::new();
        for (i, c) in r.iter().enumerate() {
            if i + 1 == r.len() {
                line.push_str(c);
            } else {
                line.push_str(c);
                line.extend(std::iter::repeat_n(' ', width[i] - c.chars().count() + 2));
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// A size in k (at least 1k) or M.
pub(super) fn size(bytes: u64) -> String {
    if bytes < 1 << 20 {
        format!("{}k", bytes.div_ceil(1024).max(1))
    } else {
        format!("{:.1}M", bytes as f64 / (1 << 20) as f64)
    }
}

/// A coordinate: whole numbers without a point.
pub(super) fn num(n: f64) -> String {
    if n.fract() == 0. && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n:.1}")
    }
}
