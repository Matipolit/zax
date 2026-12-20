//! Pictures: a large one shrunk into a column, the same zoomed in a viewer, a thumbnail filled
//! and rounded, and a gradient. With `--shot PATH` it writes a screenshot there and quits.
//!
//!   cargo run --release --example pictures [-- --shot out.png]

use std::time::Duration;

use zax::{Fit, ImageData, Options, ViewExt, column, image, reactive, row, text};

/// A test card: colour ramps across and down, a fine checker (aliasing shows as moiré when
/// shrunk badly), and a white frame.
fn card(w: u32, h: u32) -> ImageData {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let frame = x < 8 || y < 8 || x >= w - 8 || y >= h - 8;
            let checker = ((x / 2) + (y / 2)) % 2 == 0 && y > h / 2;
            let (r, g, b) = if frame {
                (255, 255, 255)
            } else if checker {
                (20, 20, 20)
            } else {
                ((x * 255 / w) as u8, (y * 255 / h) as u8, 160)
            };
            px.extend_from_slice(&[r, g, b, 255]);
        }
    }
    ImageData::from_rgba(w, h, px)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let shot = args.iter().position(|a| a == "--shot").and_then(|i| args.get(i + 1)).cloned();
    let pic = card(2000, 1200);
    let options = Options { title: "pictures".into(), size: (900, 600), ..Options::default() };
    zax::run(options, move |cx| {
        if let Some(path) = shot {
            let window = cx.window();
            reactive::timeout(Duration::from_millis(800), move || {
                let w = window.clone();
                window.screenshot(path.clone(), move |r| {
                    if let Err(e) = r {
                        eprintln!("screenshot: {e}");
                    }
                    w.quit();
                });
            });
        }
        let (a, b, c) = (pic.clone(), pic.clone(), pic);
        row((
            column((text("Shrunk to 300 wide"), image(a).max_width(300.0).radius(8.0))).gap(8.0).width(320.0),
            column((
                text("Zoomed 2× on its middle"),
                image(b).fit(Fit::Zoom { zoom: 2.0, center: (1000.0, 600.0) }).size(300.0, 200.0),
                text("Thumbnail, filled"),
                image(c).fit(Fit::Cover).size(64.0, 64.0).radius(8.0),
                text("Gradient"),
                column(()).size(300.0, 60.0).radius(8.0).background_gradient(([0.9, 0.3, 0.2, 1.0], [0.1, 0.2, 0.9, 0.0])),
            ))
            .gap(8.0),
        ))
        .gap(24.0)
        .padding(24.0)
        .align_start()
    })
    .unwrap();
}
