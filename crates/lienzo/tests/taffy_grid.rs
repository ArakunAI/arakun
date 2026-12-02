use taffy::prelude::*;

#[test]
fn fixed_last_track_counts_its_item_height() {
    let mut t: TaffyTree<()> = TaffyTree::new();
    let short = t
        .new_leaf(Style {
            size: Size {
                width: auto(),
                height: length(24.),
            },
            ..Default::default()
        })
        .unwrap();
    let tall_child = t
        .new_leaf(Style {
            size: Size {
                width: auto(),
                height: length(72.),
            },
            ..Default::default()
        })
        .unwrap();
    let tall = t
        .new_with_children(Style::default(), &[tall_child])
        .unwrap();
    let grid = t
        .new_with_children(
            Style {
                display: Display::Grid,
                grid_template_columns: vec![fr(1.), length(300.)],
                size: Size {
                    width: length(800.),
                    height: auto(),
                },
                ..Default::default()
            },
            &[short, tall],
        )
        .unwrap();
    t.compute_layout(
        grid,
        Size {
            width: AvailableSpace::Definite(800.),
            height: AvailableSpace::MaxContent,
        },
    )
    .unwrap();
    eprintln!(
        "grid {:?} tall {:?}",
        t.layout(grid).unwrap().size,
        t.layout(tall).unwrap().size
    );
    assert_eq!(t.layout(grid).unwrap().size.height, 72.);
}
