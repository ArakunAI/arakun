//! An image of the person's as a bot's picture. The bot keeps a small square
//! copy of its own, so the original can move and a photo costs no memory.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, imageops::FilterType};

use super::look::{Picture, Show};

/// The folder of the copies, next to the bots' folders: a template and the
/// bots made from it share one.
const IMAGES: &str = "images";
/// A copy's side: sharp at the largest size shown, on a 2x screen.
const SIDE: u32 = 256;
/// The largest file read; a camera's photo is under it.
const MAX_BYTES: u64 = 40 * 1024 * 1024;

/// `bytes` as a square PNG, cut from the middle.
fn square(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let err = |e: image::ImageError| e.to_string();
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(err)?;
    // A phone stores a photo sideways with a note to turn it.
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).map_err(err)?;
    picture.apply_orientation(orientation);
    let side = picture.width().min(picture.height());
    let cut = picture.crop_imm(
        (picture.width() - side) / 2,
        (picture.height() - side) / 2,
        side,
        side,
    );
    let small = if side > SIDE {
        cut.resize_exact(SIDE, SIDE, FilterType::Triangle)
    } else {
        cut
    };
    let mut out = Vec::new();
    small
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(err)?;
    Ok(out)
}

/// Copies the image at `from` in, and returns the name `Picture::image`
/// takes. The same image is kept once. Blocking.
pub fn keep(root: &Path, from: &Path) -> Result<String, String> {
    let size = std::fs::metadata(from).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err(format!("{} is too large", from.display()));
    }
    let png = square(&std::fs::read(from).map_err(|e| e.to_string())?)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&png, &mut h);
    let name = format!("{:016x}.png", std::hash::Hasher::finish(&h));
    let dir = root.join(IMAGES);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    crate::durable::write(&dir.join(&name), &png).map_err(|e| e.to_string())?;
    Ok(name)
}

/// The image `picture` shows, or None for its raccoon or icon.
pub fn file(root: &Path, picture: &Picture) -> Option<PathBuf> {
    let image = picture.image.as_deref();
    path(root, image.filter(|_| picture.show == Show::Image)?)
}

/// Where the copy called `name` is. A bot can write its own record, so only a
/// plain name inside the folder counts.
pub fn path(root: &Path, name: &str) -> Option<PathBuf> {
    let plain = name
        .strip_suffix(".png")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_hexdigit()));
    plain.then(|| root.join(IMAGES).join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_image_is_cut_to_a_small_square_and_kept_once() {
        let t = crate::stored::tests::scratch("bots-picture");
        let from = t.as_path().join("wide.png");
        // Red at the sides, blue in the middle.
        image::RgbImage::from_fn(900, 300, |x, _| {
            image::Rgb(if (300..600).contains(&x) {
                [0, 0, 255]
            } else {
                [255, 0, 0]
            })
        })
        .save(&from)
        .unwrap();
        let name = keep(t.as_path(), &from).unwrap();
        assert_eq!(keep(t.as_path(), &from).unwrap(), name);
        let picture = Picture {
            show: Show::Image,
            image: Some(name),
            ..Picture::default()
        };
        let kept = image::open(file(t.as_path(), &picture).unwrap()).unwrap();
        assert_eq!((kept.width(), kept.height()), (SIDE, SIDE));
        let kept = kept.to_rgb8();
        assert_eq!(kept.get_pixel(1, 128).0, [0, 0, 255]);
        assert_eq!(
            std::fs::read_dir(t.as_path().join(IMAGES)).unwrap().count(),
            1
        );
    }

    #[test]
    fn what_is_no_image_is_refused() {
        let t = crate::stored::tests::scratch("bots-picture-not");
        let from = t.as_path().join("notes.png");
        std::fs::write(&from, "not a picture").unwrap();
        assert!(keep(t.as_path(), &from).is_err());
        assert!(keep(t.as_path(), &t.as_path().join("gone.png")).is_err());
    }

    #[test]
    fn a_record_names_no_file_outside_the_folder() {
        for name in [
            "../pip/bot.png",
            "C:\\x.png",
            "/etc/passwd",
            ".png",
            "a b.png",
        ] {
            let picture = Picture {
                show: Show::Image,
                image: Some(name.into()),
                ..Picture::default()
            };
            assert_eq!(file(Path::new("root"), &picture), None, "{name}");
        }
        assert_eq!(file(Path::new("root"), &Picture::default()), None);
    }
}
