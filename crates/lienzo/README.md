# lienzo

Renders the HTML/CSS dialect of Arakun's design canvas without a browser: the HTML
and CSS agents write for designs (block, flex and grid layout, web fonts, backgrounds,
gradients, borders, shadows, masks, images, SVG), with no scripts and no interaction.
The goal is the pixels Chrome draws on Linux for the same page.

Apps use it through the embed API (`lienzo::embed`). On its own:

    cargo run -p lienzo --release -- in.html out.png <width> <height> [--scale 2] [--base <url>]

`<width>`×`<height>` is the viewport in CSS px. `--scale` is the device scale factor (1
by default): with 2 the PNG is twice the viewport, as Chrome renders at
deviceScaleFactor 2 (layout in CSS px, glyphs, borders, shadows and images drawn at
the device size). The embed API takes it as `embed::Options::scale`.

`fonts/` holds web fonts designs often use, all under the SIL Open Font License (see
`fonts/OFL.txt`). `LIENZO_FONTS` points at another folder. Images and fonts a page
links to by absolute URL are fetched over the network and kept in `LIENZO_CACHE` (the
user cache folder by default). Relative URLs (`x.png`, `/i/x.png`) are fetched only
when there is something to resolve them against: the page's URL, given with `--base
<url>` (`embed::Options::base_url` in the embed API), or an absolute `<base href>` in
the page. Without one they are left out.

    cargo test -p lienzo
