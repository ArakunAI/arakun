//! Line breaking against Chromium: paragraphs in the bundled Geist at several weights,
//! sizes, widths and letter-spacings must break at the same words Chromium breaks them.
//! `linebreaks/fixtures.txt` holds Chromium's breaks; `linebreaks/gen.mjs` regenerates it.
//!
//! Each word sits in its own `<span>`, so a line starts at each word whose box top differs
//! from the previous word's. `LINEBREAKS_REPORT=1` prints the totals (cases and lines that
//! differ) instead of only failing on the first mismatch.

use lienzo::embed::{Options, Page};

const FIXTURES: &str = include_str!("linebreaks/fixtures.txt");

// keep in step with `page` in linebreaks/gen.mjs
fn page(
    fonts: &std::path::Path,
    words: &[&str],
    weight: &str,
    size: &str,
    width: &str,
    ls: &str,
) -> String {
    let spans: String = words.iter().map(|w| format!("<span>{w}</span> ")).collect();
    format!(
        "<!doctype html><meta charset=utf-8><style>\
@font-face{{font-family:G;src:url(\"file://{}/Geist[wght].ttf\");font-weight:100 900}}\
*{{margin:0;padding:0}}\
p{{font-family:G,sans-serif;font-weight:{weight};font-size:{size}px;letter-spacing:{ls}em;max-width:{width}px;line-height:1.3}}\
</style><p>{spans}</p>",
        fonts.display()
    )
}

#[test]
fn lines_break_where_chromium_breaks_them() {
    let opts = Options::default();
    let text = FIXTURES
        .lines()
        .find_map(|l| l.strip_prefix("# text: "))
        .expect("text header");
    let words: Vec<&str> = text.split(' ').collect();
    let mut cases = 0;
    let mut wrong = Vec::new();
    for line in FIXTURES.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('|').collect();
        let [family, weight, size, width, ls, expected] = f[..] else {
            panic!("bad fixture line {line:?}");
        };
        assert_eq!(family, "Geist");
        let html = page(&opts.fonts_dir, &words, weight, size, width, ls);
        let mut p = Page::new(&html, &opts);
        p.render(800, 1200, 0.);
        let tops: Vec<f32> = (0..p.node_count() as u32)
            .map(lienzo::embed::NodeRef)
            .filter(|&n| p.tag(n) == "span")
            .map(|n| p.boxes(n).unwrap().border.bounds()[1])
            .collect();
        assert_eq!(tops.len(), words.len(), "{line}");
        let got: Vec<String> = (0..tops.len())
            .filter(|&i| i == 0 || (tops[i] - tops[i - 1]).abs() > 1.)
            .map(|i| i.to_string())
            .collect();
        cases += 1;
        if got.join(",") != expected {
            wrong.push(format!(
                "{family} {weight} {size}px max-width {width}px letter-spacing {ls}em:\n  chromium {expected}\n  lienzo   {}",
                got.join(",")
            ));
        }
    }
    if std::env::var_os("LINEBREAKS_REPORT").is_some() {
        eprintln!("{} of {cases} cases break differently", wrong.len());
    }
    assert!(
        wrong.is_empty(),
        "{} of {cases} cases break differently, first:\n{}",
        wrong.len(),
        wrong[0]
    );
}
