//! Text recognition (OCR) for scanned pages.
//! On Windows this uses the OCR built into Windows 10/11 (Windows.Media.Ocr): nothing to install.
//! On the Mac it uses the text recognition built into macOS (Vision): nothing to install.
//! Elsewhere it uses the `tesseract` command if present (used for testing on Linux).

/// One recognised word, box in pixels of the image passed in.
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[cfg(windows)]
pub use win::recognise;
#[cfg(target_os = "macos")]
pub use mac::recognise;
#[cfg(not(any(windows, target_os = "macos")))]
pub use tess::recognise;

#[cfg(windows)]
mod win {
    use super::Word;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;


    /// Recognises text in an RGB image. Returns lines of words, boxes in pixels.
    pub fn recognise(rgb: &[u8], width: usize, height: usize) -> Result<Vec<Vec<Word>>, String> {
        let rgb = rgb.to_vec();
        // WinRT calls run on their own thread, away from the window's thread.
        std::thread::spawn(move || run(&rgb, width, height))
            .join()
            .map_err(|_| "OCR thread failed".to_string())?
    }

    fn run(rgb: &[u8], width: usize, height: usize) -> Result<Vec<Vec<Word>>, String> {
        let e = |what: &str| {
            let what = what.to_string();
            move |err: windows::core::Error| format!("{what}: {}", err.message())
        };
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(e("Windows text recognition is not available"))?;
        let max = OcrEngine::MaxImageDimension().unwrap_or(10_000) as usize;
        if width > max || height > max {
            return Err(format!("Page image too large for Windows text recognition ({width}x{height}, limit {max})"));
        }
        let mut bgra = Vec::with_capacity(width * height * 4);
        for px in rgb.chunks_exact(3) {
            bgra.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
        let writer = DataWriter::new().map_err(e("OCR buffer"))?;
        writer.WriteBytes(&bgra).map_err(e("OCR buffer"))?;
        let buffer = writer.DetachBuffer().map_err(e("OCR buffer"))?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, width as i32, height as i32)
            .map_err(e("OCR image"))?;
        let result = engine.RecognizeAsync(&bitmap).map_err(e("OCR"))?.join().map_err(e("OCR"))?;

        let mut out = Vec::new();
        let lines = result.Lines().map_err(e("OCR result"))?;
        for i in 0..lines.Size().unwrap_or(0) {
            let Ok(line) = lines.GetAt(i) else { continue };
            let Ok(words) = line.Words() else { continue };
            let mut row = Vec::new();
            for j in 0..words.Size().unwrap_or(0) {
                let Ok(word) = words.GetAt(j) else { continue };
                let (Ok(text), Ok(r)) = (word.Text(), word.BoundingRect()) else { continue };
                row.push(Word { text: text.to_string_lossy(), x: r.X, y: r.Y, w: r.Width, h: r.Height });
            }
            if !row.is_empty() {
                out.push(row);
            }
        }
        Ok(out)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod tess {
    use super::Word;
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::process::{Command, Stdio};

    /// Recognises text in an RGB image with the `tesseract` command (TSV output).
    pub fn recognise(rgb: &[u8], width: usize, height: usize) -> Result<Vec<Vec<Word>>, String> {
        let mut child = Command::new("tesseract")
            .args(["stdin", "stdout", "tsv"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Text recognition not available (tesseract): {e}"))?;
        {
            let mut stdin = child.stdin.take().ok_or("tesseract stdin")?;
            let header = format!("P6\n{width} {height}\n255\n");
            stdin.write_all(header.as_bytes()).map_err(|e| e.to_string())?;
            stdin.write_all(rgb).map_err(|e| e.to_string())?;
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let tsv = String::from_utf8_lossy(&out.stdout);
        let mut lines: BTreeMap<(u32, u32, u32), Vec<Word>> = BTreeMap::new();
        for row in tsv.lines().skip(1) {
            let f: Vec<&str> = row.split('\t').collect();
            if f.len() < 12 || f[0] != "5" || f[11].trim().is_empty() {
                continue;
            }
            let n = |i: usize| f[i].parse::<f32>().unwrap_or(0.0);
            let key = (n(2) as u32, n(3) as u32, n(4) as u32);
            lines.entry(key).or_default().push(Word { text: f[11].to_string(), x: n(6), y: n(7), w: n(8), h: n(9) });
        }
        Ok(lines.into_values().collect())
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::Word;
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::{msg_send, AnyThread};
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSRange};
    use objc2_vision::{
        VNImageRequestHandler, VNRecognizeTextRequest, VNRecognizedText, VNRectangleObservation, VNRequest,
        VNRequestTextRecognitionLevel,
    };

    /// Recognises text in an RGB image with the text recognition built into macOS (Vision).
    /// Returns lines of words, boxes in pixels, origin top-left (as on Windows).
    pub fn recognise(rgb: &[u8], width: usize, height: usize) -> Result<Vec<Vec<Word>>, String> {
        autoreleasepool(|_| run(rgb, width, height))
    }

    fn run(rgb: &[u8], width: usize, height: usize) -> Result<Vec<Vec<Word>>, String> {
        let bmp = to_bmp(rgb, width, height);
        let data = NSData::with_bytes(&bmp);
        let options = NSDictionary::new();
        let handler = VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &data, &options);

        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        // No spelling correction: it can "fix" unusual surnames, ID numbers and codes, which are
        // exactly what has to be found (it missed one "Quillfeather" in the first Mac test).
        request.setUsesLanguageCorrection(false);
        let as_request: &VNRequest = &request;
        let requests = NSArray::from_slice(&[as_request]);
        handler
            .performRequests_error(&requests)
            .map_err(|e| format!("macOS text recognition failed: {}", e.localizedDescription()))?;

        let (w, h) = (width as f32, height as f32);
        let mut out = Vec::new();
        let Some(results) = request.results() else { return Ok(out) };
        for obs in results.iter() {
            let candidates = obs.topCandidates(1);
            let Some(cand) = candidates.firstObject() else { continue };
            let text = cand.string().to_string();
            // Vision boxes are 0..1 with the origin at the bottom-left; flip to top-left pixels.
            let to_px = |x: f64, y: f64, bw: f64, bh: f64| -> (f32, f32, f32, f32) {
                (x as f32 * w, (1.0 - y as f32 - bh as f32) * h, bw as f32 * w, bh as f32 * h)
            };
            let line = unsafe { obs.boundingBox() };
            let (lx, ly, lw, lh) = to_px(line.origin.x, line.origin.y, line.size.width, line.size.height);
            let words = split_words(&text);
            let total_chars = text.chars().count().max(1) as f32;
            let mut row = Vec::new();
            for (word, start16, len16, char_start, char_len) in words {
                let (x, y, ww, wh) = match word_box(&cand, start16, len16) {
                    Some(r) => to_px(r.origin.x, r.origin.y, r.size.width, r.size.height),
                    // No box for this word: share out the line's box by character count.
                    None => (lx + lw * char_start as f32 / total_chars, ly, lw * char_len as f32 / total_chars, lh),
                };
                row.push(Word { text: word, x, y, w: ww, h: wh });
            }
            if !row.is_empty() {
                out.push(row);
            }
        }
        Ok(out)
    }

    /// The box of the characters [start, start+len) (UTF-16 units) of a recognised line.
    fn word_box(cand: &VNRecognizedText, start: usize, len: usize) -> Option<objc2_core_foundation::CGRect> {
        let range = NSRange::new(start, len);
        let r: Result<Retained<VNRectangleObservation>, Retained<NSError>> =
            unsafe { msg_send![cand, boundingBoxForRange: range, error: _] };
        let r = r.ok()?;
        Some(unsafe { r.boundingBox() })
    }

    /// Splits a line at whitespace: (word, UTF-16 start, UTF-16 length, char start, char length).
    fn split_words(text: &str) -> Vec<(String, usize, usize, usize, usize)> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let (mut start16, mut pos16, mut start_c) = (0, 0, 0);
        for (ci, ch) in text.chars().enumerate() {
            if ch.is_whitespace() {
                if !cur.is_empty() {
                    let n = cur.chars().count();
                    out.push((std::mem::take(&mut cur), start16, pos16 - start16, start_c, n));
                }
            } else {
                if cur.is_empty() {
                    start16 = pos16;
                    start_c = ci;
                }
                cur.push(ch);
            }
            pos16 += ch.len_utf16();
        }
        if !cur.is_empty() {
            let n = cur.chars().count();
            out.push((cur, start16, pos16 - start16, start_c, n));
        }
        out
    }

    /// A 24-bit BMP file of the RGB image, which Vision can read.
    fn to_bmp(rgb: &[u8], width: usize, height: usize) -> Vec<u8> {
        let row = (width * 3 + 3) & !3;
        let size = 54 + row * height;
        let mut b = Vec::with_capacity(size);
        b.extend_from_slice(b"BM");
        b.extend_from_slice(&(size as u32).to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&54u32.to_le_bytes());
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&(width as i32).to_le_bytes());
        b.extend_from_slice(&(height as i32).to_le_bytes()); // positive: rows stored bottom-up
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&24u16.to_le_bytes());
        b.extend_from_slice(&[0; 4]); // no compression
        b.extend_from_slice(&((row * height) as u32).to_le_bytes());
        b.extend_from_slice(&2835i32.to_le_bytes()); // 72 dpi
        b.extend_from_slice(&2835i32.to_le_bytes());
        b.extend_from_slice(&[0; 8]);
        for y in (0..height).rev() {
            let line = &rgb[y * width * 3..(y + 1) * width * 3];
            for px in line.chunks_exact(3) {
                b.extend_from_slice(&[px[2], px[1], px[0]]);
            }
            b.resize(b.len() + (row - width * 3), 0);
        }
        b
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn words_and_utf16_offsets() {
            let w = super::split_words("Ms  Zoë Smith");
            let got: Vec<_> = w.iter().map(|(s, a, n, _, _)| (s.as_str(), *a, *n)).collect();
            assert_eq!(got, vec![("Ms", 0, 2), ("Zoë", 4, 3), ("Smith", 8, 5)]);
        }
        #[test]
        fn bmp_size() {
            let b = super::to_bmp(&[0u8; 5 * 2 * 3], 5, 2);
            assert_eq!(b.len(), 54 + 16 * 2);
        }
    }
}
