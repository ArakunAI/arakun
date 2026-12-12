//! What an edit costs on a real frame: an inline style or text edit, laid out again with
//! `Page::edit`, and the regions it repaints.
//! Usage: editbench <in.html> <w> <h> [scale] [runs]
//! Checks that the old frame with only the dirty regions repainted equals the new frame.
use lienzo::embed::{NodeRef, Options, Page};
use std::time::{Duration, Instant};

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let html = std::fs::read_to_string(&a[1]).unwrap();
    let (w, h): (u32, u32) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let scale: f32 = a.get(4).map_or(2., |v| v.parse().unwrap());
    let runs: usize = a.get(5).map_or(15, |v| v.parse().unwrap());
    let t = Instant::now();
    let mut page = Page::new(
        &html,
        &Options {
            scale,
            ..Options::default()
        },
    );
    let rec = page.record(w, h, 0., scale);
    println!(
        "new + first record: {:.1} ms ({} elements)",
        ms(t.elapsed()),
        page.node_count()
    );
    let (dw, dh) = rec.size();
    let t = Instant::now();
    page.hit(w as f32 / 2., h as f32 / 3.);
    let first_hit = t.elapsed();
    let t = Instant::now();
    for i in 0..100 {
        page.hit((i * 13 % w as usize) as f32, (i * 29 % h as usize) as f32);
    }
    println!(
        "first hit (indexes): {:.2} ms, then {:.1} µs per hit",
        ms(first_hit),
        t.elapsed().as_secs_f64() * 1e6 / 100.
    );
    // a text element in view (the fourth, else the last there is), and a container
    // around it
    let texts: Vec<NodeRef> = (0..page.node_count() as u32)
        .map(NodeRef)
        .filter(|&n| page.text(n).is_some() && page.source(n).is_some() && page.rendered(n))
        .collect();
    let Some(&text_el) = texts.get(3).or(texts.last()) else {
        eprintln!("no text element to edit in {}", a[1]);
        std::process::exit(1);
    };
    let container = page
        .parent(text_el)
        .filter(|&p| page.source(p).is_some())
        .unwrap_or(text_el);
    println!(
        "text element: <{}> {:?}; container: <{}> {:?}",
        page.tag(text_el),
        page.display_name(text_el),
        page.tag(container),
        page.display_name(container)
    );
    let path_t = page.path(text_el);
    let path_c = page.path(container);
    // an edit to a value the element already has is None: the page stays as it is
    type Make = Box<dyn Fn(&Page, usize) -> String>;
    let cases: Vec<(&str, Make)> = vec![
        (
            "color",
            Box::new(move |p: &Page, i| {
                let n = p.node_at_path(&path_t).unwrap();
                p.set_inline_style(n, "color", if i % 2 == 0 { "#e33" } else { "#3a3" })
                    .map_or_else(|| p.html().to_string(), |e| e.apply(p.html()))
            }),
        ),
        (
            "text",
            Box::new({
                let path = page.path(text_el);
                move |p: &Page, i| {
                    let n = p.node_at_path(&path).unwrap();
                    p.set_text(
                        n,
                        if i % 2 == 0 {
                            "Edited text"
                        } else {
                            "Edited text, longer this time"
                        },
                    )
                    .map_or_else(|| p.html().to_string(), |e| e.apply(p.html()))
                }
            }),
        ),
        (
            "padding (relayout)",
            Box::new(move |p: &Page, i| {
                let n = p.node_at_path(&path_c).unwrap();
                p.set_inline_style(n, "padding-top", if i % 2 == 0 { "20px" } else { "4px" })
                    .map_or_else(|| p.html().to_string(), |e| e.apply(p.html()))
            }),
        ),
    ];
    for (name, make) in &cases {
        let (mut parse, mut layout, mut diff, mut total, mut share, mut raster) =
            (vec![], vec![], vec![], vec![], vec![], vec![]);
        let mut bad = 0usize;
        for i in 0..runs {
            let next = make(&page, i);
            let old = page.record(w, h, 0., scale).render_region([0, 0, dw, dh]);
            let t = Instant::now();
            let ed = page.edit(&next, w, h, 0., scale);
            total.push(ms(t.elapsed()));
            parse.push(ms(ed.parse));
            layout.push(ms(ed.layout));
            diff.push(ms(ed.diff));
            share.push(
                ed.dirty
                    .iter()
                    .map(|r| r[2] as f64 * r[3] as f64)
                    .fold(0., |a, b| a + b)
                    / (dw as f64 * dh as f64),
            );
            let t = Instant::now();
            let parts: Vec<_> = ed
                .dirty
                .iter()
                .map(|r| ed.recorded.render_region(*r))
                .collect();
            raster.push(ms(t.elapsed()));
            {
                let mut old = old;
                for part in parts {
                    for y in 0..part.height {
                        let at = ((part.origin[1] + y) * dw + part.origin[0]) as usize;
                        let row = (y * part.width) as usize;
                        old.pixels[at..at + part.width as usize]
                            .copy_from_slice(&part.pixels[row..row + part.width as usize]);
                    }
                }
                let full = ed.recorded.render_region([0, 0, dw, dh]);
                bad += full
                    .pixels
                    .iter()
                    .zip(&old.pixels)
                    .filter(|(a, b)| a != b)
                    .count();
            }
        }
        println!(
            "{name:20} edit {:.2} ms (parse {:.2}, layout+record {:.2}, diff {:.2}); dirty {:.1}% of the page, rastered in {:.2} ms; {bad} pixels wrong in {runs} runs",
            median(total),
            median(parse),
            median(layout),
            median(diff),
            median(share) * 100.,
            median(raster)
        );
    }
}
