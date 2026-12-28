use updraft_core::Rect;
use updraft_platform::{Frame, PlatformError};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
    SRCCOPY, SelectObject,
};

use crate::{os, window::virtual_screen};

/// Copies part of the screen. Pictures are taken one at a time and on request,
/// so plain GDI is enough.
pub(crate) fn grab(area: Rect) -> Result<Frame, PlatformError> {
    let area = area
        .intersection(virtual_screen())
        .ok_or_else(|| PlatformError::Os("the window is not on the screen".into()))?;
    let (width, height) = (area.w.unsigned_abs(), area.h.unsigned_abs());
    let mut bgrx = vec![0u8; width as usize * height as usize * 4];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).unwrap_or(0),
            biWidth: area.w,
            // Negative means that the top row comes first.
            biHeight: -area.h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: every object made here is released here. `bgrx` has room for
    // `height` rows of `width` 4-byte pixels, as `info` describes.
    let (copied, rows) = unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, area.w, area.h);
        let old = SelectObject(memory, bitmap.into());
        let copied = BitBlt(
            memory,
            0,
            0,
            area.w,
            area.h,
            Some(screen),
            area.x,
            area.y,
            SRCCOPY | CAPTUREBLT,
        );
        // The bitmap must not be selected while its bits are read.
        SelectObject(memory, old);
        let rows = GetDIBits(
            memory,
            bitmap,
            0,
            height,
            Some(bgrx.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        (copied, rows)
    };
    copied.map_err(os)?;
    if rows != area.h {
        return Err(PlatformError::Os("the screen could not be read".into()));
    }
    let rgb = bgrx.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
    Ok(Frame { area, width, height, rgb })
}
