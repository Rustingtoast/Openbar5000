//! The year in review's summary card, shared as a picture: taken from the
//! window as it shows -- at the display's own resolution, so twice the
//! size on a Retina or other high-density screen -- with its rounded
//! corners see-through, then saved as a PNG or copied to the clipboard.

use image::RgbaImage;
use std::path::{Path, PathBuf};

/// The summary card's corner radius, in logical pixels: as in
/// `year_review.slint`.
pub const CORNER_RADIUS: f32 = 18.0;

/// Where something is in a window, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The card, cut out of a snapshot of the window it shows in (`scale`:
/// physical pixels per logical one). `None` when the area isn't in the
/// snapshot at all.
pub fn cut_out(shot: &RgbaImage, area: Area, scale: f32) -> Option<RgbaImage> {
    let to_px = |v: f32| (v * scale).round().max(0.0) as u32;
    let (x, y) = (to_px(area.x), to_px(area.y));
    if x >= shot.width() || y >= shot.height() {
        return None;
    }
    let width = to_px(area.width).min(shot.width() - x);
    let height = to_px(area.height).min(shot.height() - y);
    if width == 0 || height == 0 {
        return None;
    }
    let mut card = image::imageops::crop_imm(shot, x, y, width, height).to_image();
    round_corners(&mut card, CORNER_RADIUS * scale);
    Some(card)
}

/// Makes what's outside rounded corners of `radius` pixels see-through,
/// smoothly at the edge.
fn round_corners(picture: &mut RgbaImage, radius: f32) {
    let (w, h) = (picture.width(), picture.height());
    let radius = radius.min(w as f32 / 2.0).min(h as f32 / 2.0);
    if radius <= 0.0 {
        return;
    }
    let (right, bottom) = (w as f32 - radius, h as f32 - radius);
    for py in 0..h {
        // Each pixel by its centre; only the corners' squares change.
        let cy = py as f32 + 0.5;
        let oy = if cy < radius { radius } else if cy > bottom { bottom } else { continue };
        for px in 0..w {
            let cx = px as f32 + 0.5;
            let ox = if cx < radius { radius } else if cx > right { right } else { continue };
            // How far out of the corner's circle, as how much is covered.
            let distance = ((cx - ox).powi(2) + (cy - oy).powi(2)).sqrt();
            let coverage = (radius - distance + 0.5).clamp(0.0, 1.0);
            let pixel = picture.get_pixel_mut(px, py);
            pixel[3] = (f32::from(pixel[3]) * coverage).round() as u8;
        }
    }
}

/// The name the picture is offered under: "Openbar5000 2026 in music.png".
pub fn file_name(year: i32) -> String {
    format!("Openbar5000 {year} in music.png")
}

/// Where the save dialog starts: the Downloads folder, when there's one.
pub fn downloads_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    #[cfg(not(windows))]
    let home = Some(crate::settings::home_dir());
    home.map(|home| home.join("Downloads")).filter(|dir| dir.is_dir())
}

/// Saves the picture as a PNG at `path` (".png" added when it has no
/// such ending).
pub fn save(picture: &RgbaImage, path: &Path) -> Result<PathBuf, String> {
    let path = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        path.to_path_buf()
    } else {
        let mut name = path.as_os_str().to_owned();
        name.push(".png");
        PathBuf::from(name)
    };
    picture.save_with_format(&path, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(path)
}

thread_local! {
    /// The clipboard, kept for as long as the app runs: on Linux, what's
    /// copied is handed out by the app that copied it, for as long as its
    /// clipboard is open.
    static CLIPBOARD: std::cell::RefCell<Option<arboard::Clipboard>> = const { std::cell::RefCell::new(None) };
}

/// Puts the picture on the system clipboard.
pub fn copy(picture: &RgbaImage) -> Result<(), String> {
    CLIPBOARD.with(|clipboard| {
        let mut clipboard = clipboard.borrow_mut();
        if clipboard.is_none() {
            *clipboard = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
        }
        let image = arboard::ImageData {
            width: picture.width() as usize,
            height: picture.height() as usize,
            bytes: std::borrow::Cow::Borrowed(picture.as_raw()),
        };
        clipboard.as_mut().expect("opened above").set_image(image).map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 200, 255]))
    }

    #[test]
    fn the_card_is_cut_out_at_the_screens_density() {
        let shot = filled(800, 600);
        let card = cut_out(&shot, Area { x: 50.0, y: 40.0, width: 100.0, height: 80.0 }, 2.0).unwrap();
        assert_eq!(card.dimensions(), (200, 160));
        // Its middle is the window's, untouched.
        assert_eq!(card.get_pixel(100, 80), shot.get_pixel(200, 160));
    }

    #[test]
    fn its_corners_are_see_through_and_its_edges_are_not() {
        let card = cut_out(&filled(400, 400), Area { x: 0.0, y: 0.0, width: 200.0, height: 100.0 }, 1.0).unwrap();
        let (w, h) = card.dimensions();
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_eq!(card.get_pixel(x, y)[3], 0, "corner {x},{y}");
        }
        // The middle of each edge, and well inside, stay solid.
        for (x, y) in [(w / 2, 0), (0, h / 2), (w - 1, h / 2), (w / 2, h - 1), (w / 2, h / 2)] {
            assert_eq!(card.get_pixel(x, y)[3], 255, "edge {x},{y}");
        }
        // Along the curve, in between: smooth, not stepped.
        let edge = (0..CORNER_RADIUS as u32).map(|x| card.get_pixel(x, 2)[3]).collect::<Vec<_>>();
        assert!(edge.iter().any(|&a| a > 0 && a < 255), "{edge:?}");
    }

    #[test]
    fn an_area_off_the_window_is_none_and_one_partly_on_is_cut_to_it() {
        let shot = filled(100, 100);
        assert!(cut_out(&shot, Area { x: 200.0, y: 0.0, width: 50.0, height: 50.0 }, 1.0).is_none());
        assert!(cut_out(&shot, Area { x: 10.0, y: 10.0, width: 0.0, height: 50.0 }, 1.0).is_none());
        let card = cut_out(&shot, Area { x: 60.0, y: 70.0, width: 80.0, height: 80.0 }, 1.0).unwrap();
        assert_eq!(card.dimensions(), (40, 30));
        // A card smaller than its corners: still fine.
        let tiny = cut_out(&shot, Area { x: 0.0, y: 0.0, width: 6.0, height: 4.0 }, 1.0).unwrap();
        assert_eq!(tiny.dimensions(), (6, 4));
    }

    #[test]
    fn it_is_saved_as_a_png_that_reads_back() {
        let dir = std::env::temp_dir().join(format!("openbar5000-share-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let card = cut_out(&filled(300, 300), Area { x: 0.0, y: 0.0, width: 120.0, height: 90.0 }, 1.0).unwrap();
        let path = save(&card, &dir.join(file_name(2026).trim_end_matches(".png"))).unwrap();
        assert_eq!(path.file_name().unwrap(), "Openbar5000 2026 in music.png");
        let back = image::open(&path).unwrap().to_rgba8();
        assert_eq!(back, card);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
