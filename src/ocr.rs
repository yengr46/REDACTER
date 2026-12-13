//! Text recognition (OCR) for scanned pages.
//! On Windows this uses the OCR built into Windows 10/11 (Windows.Media.Ocr): nothing to install.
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
#[cfg(not(windows))]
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

#[cfg(not(windows))]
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
