use crate::episodes::ahash_16;
use crate::sources::browser::ScreenRect;

#[cfg(any(windows, test))]
type PixelRect = (i32, i32, i32, i32);

/// Capture the foreground client area as PNG, optionally cropping to a
/// screen-coordinate region (for example the browser document viewport) and
/// blacking out sensitive field rectangles before OCR.
#[cfg(windows)]
pub fn capture_foreground_png_region(
    hwnd: isize,
    region: Option<ScreenRect>,
    redact: &[ScreenRect],
) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{POINT, HWND};
    use windows::Win32::Graphics::Gdi::{
        BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
        GetDC, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDIBits,
        SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    unsafe {
        let hwnd = HWND(hwnd as *mut _);
        let mut rect = windows::Win32::Foundation::RECT::default();
        GetClientRect(hwnd, &mut rect).ok()?;
        let w = (rect.right - rect.left).max(1);
        let h = (rect.bottom - rect.top).max(1);
        let hdc = GetDC(hwnd);
        if hdc.0.is_null() {
            return None;
        }
        let mem = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old = SelectObject(mem, bmp);
        let copied = BitBlt(mem, 0, 0, w, h, hdc, 0, 0, SRCCOPY).is_ok();
        SelectObject(mem, old);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default()],
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(mem, bmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(hwnd, hdc);
        if !copied || lines != h {
            return None;
        }
        rgba_from_bgra(&mut buf);

        // UIA rectangles are in screen coordinates; convert to client-local.
        let mut origin = POINT { x: 0, y: 0 };
        if !ClientToScreen(hwnd, &mut origin).as_bool() {
            return None;
        }
        let to_local = |r: ScreenRect| -> PixelRect {
            (r.left - origin.x, r.top - origin.y, r.right - origin.x, r.bottom - origin.y)
        };
        let region_local = region.map(to_local);
        let redact_local: Vec<PixelRect> = redact
            .iter()
            .map(|r| {
                let p = to_local(*r);
                // Pad a few pixels so field borders/carets cannot leak into OCR.
                (p.0 - 4, p.1 - 4, p.2 + 4, p.3 + 4)
            })
            .collect();
        let (pixels, out_w, out_h) =
            crop_and_redact_rgba(&buf, w as u32, h as u32, region_local, &redact_local)?;
        let img = image::RgbaImage::from_raw(out_w, out_h, pixels)?;
        let dynimg = image::DynamicImage::ImageRgba8(img);
        let dynimg = if out_w > 1600 || out_h > 1600 {
            dynimg.resize(1600, 1600, image::imageops::FilterType::Triangle)
        } else {
            dynimg
        };
        let mut out = Vec::new();
        dynimg
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .ok()?;
        Some(out)
    }
}

#[cfg(windows)]
fn rgba_from_bgra(buf: &mut [u8]) {
    for chunk in buf.as_chunks_mut::<4>().0 {
        chunk.swap(0, 2);
        // BI_RGB stores an unused byte here, not valid PNG alpha.
        chunk[3] = 255;
    }
}

#[cfg(not(windows))]
pub fn capture_foreground_png_region(
    _hwnd: isize,
    _region: Option<ScreenRect>,
    _redact: &[ScreenRect],
) -> Option<Vec<u8>> {
    None
}

/// Crop an RGBA buffer to a local-coordinate region and paint sensitive
/// rectangles opaque black. Exposed for synthetic privacy tests.
#[cfg(any(windows, test))]
fn crop_and_redact_rgba(
    buf: &[u8],
    width: u32,
    height: u32,
    region: Option<PixelRect>,
    redacts: &[PixelRect],
) -> Option<(Vec<u8>, u32, u32)> {
    if width == 0 || height == 0 || buf.len() != (width as usize * height as usize * 4) {
        return None;
    }
    let (iw, ih) = (width as i32, height as i32);
    let crop = match region {
        Some((l, t, r, b)) => {
            let l = l.clamp(0, iw);
            let t = t.clamp(0, ih);
            let r = r.clamp(0, iw);
            let b = b.clamp(0, ih);
            if r <= l || b <= t {
                return None;
            }
            (l, t, r, b)
        }
        None => (0, 0, iw, ih),
    };
    let (cx, cy, cw, ch) = (crop.0, crop.1, crop.2 - crop.0, crop.3 - crop.1);
    let mut out = vec![0u8; (cw as usize) * (ch as usize) * 4];
    for y in 0..ch {
        let src = (((cy + y) * iw + cx) * 4) as usize;
        let dst = ((y * cw) * 4) as usize;
        out[dst..dst + (cw as usize) * 4].copy_from_slice(&buf[src..src + (cw as usize) * 4]);
    }
    for &(rl, rt, rr, rb) in redacts {
        let l = rl.max(cx).min(crop.2);
        let t = rt.max(cy).min(crop.3);
        let r = rr.max(cx).min(crop.2);
        let b = rb.max(cy).min(crop.3);
        if r <= l || b <= t {
            continue;
        }
        for y in (t - cy)..(b - cy) {
            for x in (l - cx)..(r - cx) {
                let idx = (((y * cw + x) * 4) as usize).min(out.len().saturating_sub(4));
                let px = &mut out[idx..idx + 4];
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
                px[3] = 255;
            }
        }
    }
    Some((out, cw as u32, ch as u32))
}

pub fn perceptual_hash_png(png: &[u8]) -> Option<u64> {
    let img = image::load_from_memory(png).ok()?.to_luma8();
    let small = image::imageops::resize(&img, 8, 8, image::imageops::FilterType::Triangle);
    Some(ahash_16(small.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_png_bytes() {
        let img = image::RgbaImage::from_pixel(32, 32, image::Rgba([10, 20, 30, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert!(perceptual_hash_png(&png).is_some());
    }

    #[test]
    fn crop_and_redaction_black_out_sensitive_fields() {
        // 4x2 RGBA image, each pixel is (x, y, 7, 255).
        let (w, h) = (4u32, 2u32);
        let mut buf = Vec::new();
        for y in 0..h {
            for x in 0..w {
                buf.extend_from_slice(&[x as u8, y as u8, 7, 255]);
            }
        }
        let (out, ow, oh) =
            crop_and_redact_rgba(&buf, w, h, Some((1, 0, 4, 2)), &[(2, 0, 3, 1)]).unwrap();
        assert_eq!((ow, oh), (3, 2));
        let px = |x: usize, y: usize| {
            let i = (y * 3 + x) * 4;
            [out[i], out[i + 1], out[i + 2], out[i + 3]]
        };
        // Cropped origin is x=1; local x=1,y=0 corresponds to source (2,0).
        assert_eq!(px(0, 0), [1, 0, 7, 255]);
        assert_eq!(px(1, 0), [0, 0, 0, 255]);
        assert_eq!(px(2, 0), [3, 0, 7, 255]);
        assert_eq!(px(1, 1), [2, 1, 7, 255]);
        assert!(crop_and_redact_rgba(&[], 0, 0, None, &[]).is_none());
    }
}
