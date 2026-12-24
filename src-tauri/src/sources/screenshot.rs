use crate::episodes::ahash_16;

#[cfg(windows)]
pub fn capture_foreground_png(hwnd: isize) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDIBits, SRCCOPY,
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
        let _ = BitBlt(mem, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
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
        GetDIBits(mem, bmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(hwnd, hdc);
        rgba_from_bgra(&mut buf);
        let img = image::RgbaImage::from_raw(w as u32, h as u32, buf)?;
        let mut out = Vec::new();
        let dynimg = image::DynamicImage::ImageRgba8(img).resize(
            1280,
            720,
            image::imageops::FilterType::Triangle,
        );
        dynimg.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        Some(out)
    }
}

#[cfg(windows)]
fn rgba_from_bgra(buf: &mut [u8]) {
    for chunk in buf.as_chunks_mut::<4>().0 {
        chunk.swap(0, 2);
    }
}

#[cfg(not(windows))]
pub fn capture_foreground_png(_hwnd: isize) -> Option<Vec<u8>> {
    None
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
}
