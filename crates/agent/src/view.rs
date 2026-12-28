//! Turns captured pixels into an image for the model, without anything private.

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{RgbImage, codecs::jpeg::JpegEncoder, imageops};
use updraft_core::Rect;
use updraft_platform::{Capture, CaptureArea, Desktop, Frame, PlatformError, UiTree};
use updraft_policy::Policy;

use crate::exec::ImageMap;

/// Longest side of an image that is sent. Text stays readable at this size.
const MAX_SIDE: u32 = 1600;

pub struct Picture {
    pub map: ImageMap,
    pub data_url: String,
}

/// Blocking.
pub fn take(
    capture: &dyn Capture,
    desktop: &dyn Desktop,
    policy: &Policy,
    screen: &UiTree,
    full: bool,
    around: Option<Rect>,
    id: String,
) -> Result<Picture, PlatformError> {
    let area = if full { CaptureArea::FullDesktop } else { CaptureArea::ActiveWindow };
    let windows = desktop.visible_windows()?;
    let mut frame = capture.capture(area)?;
    // The front window was already allowed. Of the others, hide those that are
    // off limits, and browsers, because their address is not known.
    // Only the front window counts as covering them. Others, such as our own
    // overlay, can be see-through.
    let front = screen.window.handle;
    let mut covering: &[Rect] = &[];
    for w in &windows {
        if w.handle == front {
            covering = std::slice::from_ref(&w.bounds);
        } else if !w.ours && (is_browser(&w.app) || !policy.may_read(&w.app, None)) {
            black_out(&mut frame, w.bounds, covering);
        }
    }
    for e in screen.elements.iter().filter(|e| e.password) {
        black_out(&mut frame, e.bounds, &[]);
    }
    if let Some(area) = around.and_then(|r| {
        let wide = Rect::new(r.x - 300, r.y - 200, r.w + 600, r.h + 400);
        wide.intersection(frame.area)
    }) {
        frame = crop(&frame, area);
    }
    encode(frame, id)
}

/// `area` must lie inside the frame.
fn crop(frame: &Frame, area: Rect) -> Frame {
    let row = |y: i32| {
        let start = ((y - frame.area.y) as usize * frame.width as usize
            + (area.x - frame.area.x) as usize)
            * 3;
        &frame.rgb[start..start + area.w as usize * 3]
    };
    let rgb = (area.y..area.bottom()).flat_map(row).copied().collect();
    Frame { area, width: area.w.unsigned_abs(), height: area.h.unsigned_abs(), rgb }
}

fn is_browser(app: &str) -> bool {
    let name = app.trim_end_matches(".exe");
    ["chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "arc", "zen", "chromium", "safari"]
        .contains(&name)
}

/// Fills `area`, except where a window in front of it covers it.
fn black_out(frame: &mut Frame, area: Rect, covering: &[Rect]) {
    let Some(r) = area.intersection(frame.area) else { return };
    // Frames are captured one to one, so desktop offsets are pixel offsets.
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            if covering.iter().any(|a| a.contains(updraft_core::Point::new(x, y))) {
                continue;
            }
            let (col, row) = ((x - frame.area.x) as usize, (y - frame.area.y) as usize);
            let at = (row * frame.width as usize + col) * 3;
            if let Some(pixel) = frame.rgb.get_mut(at..at + 3) {
                pixel.fill(0);
            }
        }
    }
}

fn encode(frame: Frame, id: String) -> Result<Picture, PlatformError> {
    let bad = |_| PlatformError::Os("the screen picture could not be encoded".into());
    let (w, h) = (frame.width, frame.height);
    let mut image = RgbImage::from_raw(w, h, frame.rgb)
        .ok_or_else(|| PlatformError::Os("the screen picture has a wrong size".into()))?;
    let longest = w.max(h);
    if longest > MAX_SIDE {
        let fit = |v: u32| (u64::from(v) * u64::from(MAX_SIDE) / u64::from(longest)).max(1) as u32;
        image = imageops::resize(&image, fit(w), fit(h), imageops::FilterType::Triangle);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 85).encode_image(&image).map_err(bad)?;
    Ok(Picture {
        map: ImageMap { id, area: frame.area, width: image.width(), height: image.height() },
        data_url: format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_windows_are_black_except_where_covered() {
        let mut f = Frame { area: Rect::new(-5, 0, 10, 1), width: 10, height: 1, rgb: vec![9; 30] };
        black_out(&mut f, Rect::new(-3, 0, 6, 1), &[Rect::new(0, 0, 2, 1)]);
        let lit: Vec<bool> = f.rgb.chunks(3).map(|p| p[0] == 9).collect();
        assert_eq!(lit, [true, true, false, false, false, true, true, false, true, true]);
    }

    /// A white screen, so that every black pixel was put there by us.
    struct White;
    impl Capture for White {
        fn capture(&self, _: CaptureArea) -> Result<Frame, PlatformError> {
            Ok(Frame {
                area: Rect::new(0, 0, 100, 100),
                width: 100,
                height: 100,
                rgb: vec![255; 100 * 100 * 3],
            })
        }
    }

    #[test]
    fn a_see_through_window_does_not_uncover_a_private_one() {
        use updraft_platform_fake::{FakeDesktop, FakeWindow};
        let everything = Rect::new(0, 0, 100, 100);
        let vault = FakeWindow::new(1, "keepassxc.exe", "Vault", Rect::new(50, 0, 50, 100));
        let front = FakeWindow::new(2, "notepad.exe", "Text", Rect::new(0, 0, 60, 100));
        let mut overlay = FakeWindow::new(3, "updraft.exe", "", everything);
        overlay.info.ours = true;
        let other = FakeWindow::new(4, "gpu-overlay.exe", "", everything);
        // The last one is on top.
        let desktop = FakeDesktop::new(vec![vault, front, overlay, other]);
        let mut screen = desktop.read_tree(std::time::Duration::from_secs(1)).unwrap();
        screen.window = desktop.visible_windows().unwrap()[2].clone();
        assert_eq!(screen.window.app, "notepad.exe");
        let picture =
            take(&White, &desktop, &Policy::default(), &screen, true, None, "i1".into()).unwrap();
        let (_, data) = picture.data_url.split_once("base64,").unwrap();
        let image = image::load_from_memory(&STANDARD.decode(data).unwrap()).unwrap().to_rgb8();
        assert!(image.get_pixel(30, 50).0[0] > 240, "the front window is visible");
        assert!(image.get_pixel(55, 50).0[0] > 200, "also where it covers the vault");
        assert!(image.get_pixel(85, 50).0[0] < 15, "the vault is hidden");
    }

    #[test]
    fn a_crop_keeps_the_right_pixels() {
        let f =
            Frame { area: Rect::new(10, 10, 4, 3), width: 4, height: 3, rgb: (0..36).collect() };
        let c = crop(&f, Rect::new(12, 11, 2, 2));
        assert_eq!(c.rgb, [18, 19, 20, 21, 22, 23, 30, 31, 32, 33, 34, 35]);
        assert_eq!((c.width, c.height, c.area.x), (2, 2, 12));
    }

    #[test]
    fn large_pictures_shrink_and_keep_their_map() {
        let f = Frame {
            area: Rect::new(10, 20, 3200, 1600),
            width: 3200,
            height: 1600,
            rgb: vec![0; 3200 * 1600 * 3],
        };
        let p = encode(f, "i1".into()).unwrap();
        assert_eq!((p.map.width, p.map.height), (1600, 800));
        assert_eq!(p.map.to_screen(1599, 799), Some(updraft_core::Point::new(3209, 1619)));
        assert!(p.data_url.starts_with("data:image/jpeg;base64,/9j/"));
    }
}
