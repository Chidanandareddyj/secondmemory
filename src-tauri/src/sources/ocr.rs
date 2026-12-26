#[cfg(windows)]
pub fn ocr_png(png: &[u8]) -> Option<String> {
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

    let engine = OcrEngine::TryCreateFromUserProfileLanguages().ok()?;
    let stream = InMemoryRandomAccessStream::new().ok()?;
    let writer = DataWriter::CreateDataWriter(&stream).ok()?;
    writer.WriteBytes(png).ok()?;
    let store = writer.StoreAsync().ok()?;
    spin_until_done(|| store.Status().ok());
    store.GetResults().ok()?;
    let flush = writer.FlushAsync().ok()?;
    spin_until_done(|| flush.Status().ok());
    flush.GetResults().ok()?;
    stream.Seek(0).ok()?;
    let dec_op = BitmapDecoder::CreateAsync(&stream).ok()?;
    spin_until_done(|| dec_op.Status().ok());
    let decoder = dec_op.GetResults().ok()?;
    let bmp_op = decoder.GetSoftwareBitmapAsync().ok()?;
    spin_until_done(|| bmp_op.Status().ok());
    let bitmap = bmp_op.GetResults().ok()?;
    let rec_op = engine.RecognizeAsync(&bitmap).ok()?;
    spin_until_done(|| rec_op.Status().ok());
    let result = rec_op.GetResults().ok()?;
    // Prefer line-by-line results so OCR preserves paragraph breaks instead of
    // gluing separate regions into one run-on line.
    if let Ok(lines) = result.Lines() {
        if let Ok(n) = lines.Size() {
            let mut out = Vec::new();
            for i in 0..n.min(2000) {
                if let Ok(line) = lines.GetAt(i) {
                    if let Ok(text) = line.Text() {
                        let text = text.to_string();
                        let text = text.trim();
                        if !text.is_empty() {
                            out.push(text.to_string());
                        }
                    }
                }
            }
            if !out.is_empty() {
                return Some(out.join("\n"));
            }
        }
    }
    result.Text().ok().map(|s| s.to_string())
}

#[cfg(windows)]
fn spin_until_done(status: impl Fn() -> Option<windows::Foundation::AsyncStatus>) {
    use windows::Foundation::AsyncStatus;
    for _ in 0..500 {
        match status() {
            Some(AsyncStatus::Started) | None => {
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            _ => return,
        }
    }
}

#[cfg(not(windows))]
pub fn ocr_png(_png: &[u8]) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn ocr_absent_off_windows_is_ok() {
        let _ = super::ocr_png(&[]);
    }

    #[cfg(windows)]
    #[test]
    fn recognizes_project_synthetic_png_without_screen_capture() {
        let text = super::ocr_png(include_bytes!(
            "../../../site/screenshots/1440-demo-birthday.png"
        ))
        .expect("Windows OCR should read the synthetic project demo")
        .to_lowercase();
        assert!(text.contains("birthday"), "OCR missed the demo heading");
        assert!(text.contains("maya"), "OCR missed the demo recipient");
    }
}
