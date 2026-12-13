//! Redaction engine: finding text, applying true redaction, scrubbing hidden data,
//! and checking the result. Uses MuPDF, so redacted text is removed from the file,
//! not just covered over.

use mupdf::pdf::{PdfDocument, PdfPage, PdfRedactLineArtMethod, PdfRedactOptions, PdfWriteOptions};
use mupdf::{Colorspace, Matrix, Rect, TextPageFlags};

/// How masked text is shown in the output.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MaskStyle {
    /// Solid mid-grey box.
    BlackBox,
    /// The area is blanked and filled with a row of X's.
    Xs,
}

/// A box drawn by hand (Shift+drag) on one page, in page coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub page: usize,
    pub rect: Rect,
}

/// One character on a page, with its box, for drag-selection.
#[derive(Clone, Copy, Debug)]
pub struct CharBox {
    pub c: char,
    pub rect: Rect,
}

/// Result of checking a redacted file.
#[derive(Debug, Default)]
pub struct CheckReport {
    /// Terms still found in the output, with how many times.
    pub leaks: Vec<(String, usize)>,
    pub pages: usize,
    /// Scanned pages (numbered from 1) that could not be read back to check them.
    pub unchecked: Vec<usize>,
}

pub type Result<T> = std::result::Result<T, String>;

fn err<E: std::fmt::Display>(context: &str) -> impl FnOnce(E) -> String + '_ {
    move |e| format!("{context}: {e}")
}

/// Opens a PDF from bytes and flattens annotations and form fields into the page
/// content, so their text is visible to search and can be redacted like any other text.
pub fn open_flattened(bytes: &[u8]) -> Result<PdfDocument> {
    let mut doc = PdfDocument::from_bytes(bytes).map_err(err("Could not open PDF"))?;
    if doc.needs_password().unwrap_or(false) {
        return Err("This PDF is password-protected. Remove the password first.".into());
    }
    doc.bake(true, true).map_err(err("Could not flatten annotations"))?;
    Ok(doc)
}

pub fn page_count(doc: &PdfDocument) -> usize {
    doc.page_count().unwrap_or(0).max(0) as usize
}

fn quad_rect(q: &mupdf::Quad) -> Rect {
    let xs = [q.ul.x, q.ur.x, q.ll.x, q.lr.x];
    let ys = [q.ul.y, q.ur.y, q.ll.y, q.lr.y];
    Rect::new(
        xs.iter().cloned().fold(f32::INFINITY, f32::min),
        ys.iter().cloned().fold(f32::INFINITY, f32::min),
        xs.iter().cloned().fold(f32::NEG_INFINITY, f32::max),
        ys.iter().cloned().fold(f32::NEG_INFINITY, f32::max),
    )
}

/// How terms are matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchOpts {
    /// Capitals must match: "Ian" does not match "IAN".
    pub match_case: bool,
    /// Only whole words: "Ian" does not match inside "Australian".
    pub whole_words: bool,
}

impl Default for MatchOpts {
    fn default() -> Self {
        Self { match_case: true, whole_words: true }
    }
}

/// Normalises one character for matching: lower case (unless matching case); any kind of space, the
/// "unknown character" mark (U+FFFD, which some PDFs give for spaces), control
/// characters and soft hyphens become a plain space; dashes and curly quotes become
/// their plain forms.
/// Capitals are kept if `match_case` is set.
fn fold_char(c: char, match_case: bool) -> char {
    match c {
        '\u{FFFD}' | '\u{00AD}' => ' ',
        c if c.is_whitespace() || c.is_control() => ' ',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        '\u{2018}' | '\u{2019}' | '\u{201B}' | '\u{2032}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{2033}' => '"',
        c if match_case => c,
        c => c.to_lowercase().next().unwrap_or(c),
    }
}

/// Normalises text for matching: as fold_char, runs of spaces collapsed.
pub fn norm_text_opt(s: &str, match_case: bool) -> String {
    let mut out = String::new();
    for c in s.chars().map(|c| fold_char(c, match_case)) {
        if c == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        out.push(c);
    }
    out.trim_end().to_string()
}

/// Tidies text the user selected or typed: odd spaces become plain spaces, runs of
/// spaces collapse; capitals are kept (for display).
pub fn clean_text(s: &str) -> String {
    let mapped: String = s
        .chars()
        .map(|c| match c {
            '\u{FFFD}' | '\u{00AD}' => ' ',
            c if c.is_whitespace() || c.is_control() => ' ',
            c => c,
        })
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Finds every place `term` appears in a page's text (lines from page_text), ignoring
/// odd spaces and line breaks, and capitals / part-words as `opts` says. Returns one
/// box per line of each match, in page coordinates (points, origin top-left).
pub fn find_in_lines(lines: &[Vec<CharBox>], term: &str, opts: MatchOpts) -> Vec<Rect> {
    find_in_lines_by_line(lines, term, opts).into_iter().map(|(_, r)| r).collect()
}

/// As find_in_lines, but each box comes with the index of the line it is on.
pub fn find_in_lines_by_line(lines: &[Vec<CharBox>], term: &str, opts: MatchOpts) -> Vec<(usize, Rect)> {
    let needle: Vec<char> = norm_text_opt(term, opts.match_case).chars().collect();
    if needle.is_empty() {
        return Vec::new();
    }
    // The page as one stream of (char, line, index in line); spaces collapsed, lines
    // joined by a space so a phrase can run onto the next line.
    let mut hay: Vec<(char, usize, usize)> = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        for (ci, ch) in line.iter().enumerate() {
            let c = fold_char(ch.c, opts.match_case);
            if c == ' ' && hay.last().is_none_or(|h| h.0 == ' ') {
                continue;
            }
            hay.push((c, li, ci));
        }
        if hay.last().is_some_and(|h| h.0 != ' ') {
            hay.push((' ', usize::MAX, 0));
        }
    }
    let mut out = Vec::new();
    let n = needle.len();
    // Whole words: a term that starts (ends) with a letter or digit must not have a
    // letter or digit just before (after) it.
    let starts_word = needle[0].is_alphanumeric();
    let ends_word = needle[n - 1].is_alphanumeric();
    let mut i = 0;
    while i + n <= hay.len() {
        let edges_ok = !opts.whole_words
            || ((!starts_word || i == 0 || !hay[i - 1].0.is_alphanumeric())
                && (!ends_word || i + n == hay.len() || !hay[i + n].0.is_alphanumeric()));
        if edges_ok && (0..n).all(|k| hay[i + k].0 == needle[k]) {
            // One box per line covered by this match.
            let mut per_line: Vec<(usize, Rect)> = Vec::new();
            for &(c, li, ci) in &hay[i..i + n] {
                if c == ' ' || li == usize::MAX {
                    continue;
                }
                let r = lines[li][ci].rect;
                match per_line.iter_mut().find(|(l, _)| *l == li) {
                    Some((_, b)) => *b = Rect::new(b.x0.min(r.x0), b.y0.min(r.y0), b.x1.max(r.x1), b.y1.max(r.y1)),
                    None => per_line.push((li, r)),
                }
            }
            out.extend(per_line.into_iter().filter(|(_, r)| r.width() > 0.0 && r.height() > 0.0));
            i += n;
        } else {
            i += 1;
        }
    }
    out
}

/// The page's characters grouped into lines, in reading order.
pub fn page_lines(doc: &PdfDocument, page_no: usize) -> Vec<Vec<CharBox>> {
    let mut out = Vec::new();
    let Ok(page) = doc.load_page(page_no as i32) else { return out };
    let Ok(tp) = page.to_text_page(TextPageFlags::empty()) else { return out };
    for block in tp.blocks() {
        for line in block.lines() {
            let chars: Vec<CharBox> = line
                .chars()
                .filter_map(|ch| ch.char().map(|c| CharBox { c, rect: quad_rect(&ch.quad()) }))
                .collect();
            if !chars.is_empty() {
                out.push(chars);
            }
        }
    }
    out
}

/// Resolution text recognition runs at (1.0 = 72 dpi): 3.0 is about 216 dpi.
const OCR_SCALE: f32 = 3.0;
/// Extra margin (points) around masks on scanned pages, where recognised word boxes
/// are approximate.
const OCR_PAD: f32 = 1.5;

/// A page's text, ready for selecting and matching.
pub struct PageText {
    pub lines: Vec<Vec<CharBox>>,
    /// True if the page had no text of its own, so text recognition (OCR) was used.
    pub scanned: bool,
    /// Set if the page is a scan but text recognition failed.
    pub ocr_error: Option<String>,
}

/// The page's text: its own text if it has any; otherwise (a scan) the text read by
/// text recognition (OCR).
pub fn page_text(doc: &PdfDocument, page_no: usize) -> PageText {
    let lines = page_lines(doc, page_no);
    if !lines.is_empty() {
        return PageText { lines, scanned: false, ocr_error: None };
    }
    match ocr_page(doc, page_no) {
        Ok(lines) => PageText { lines, scanned: true, ocr_error: None },
        Err(e) => PageText { lines: Vec::new(), scanned: true, ocr_error: Some(e) },
    }
}

/// Reads a scanned page with text recognition. Each recognised word becomes one
/// CharBox per letter (the word's width shared evenly), with a space between words.
fn ocr_page(doc: &PdfDocument, page_no: usize) -> Result<Vec<Vec<CharBox>>> {
    let page = doc.load_page(page_no as i32).map_err(err("Could not load page"))?;
    let b = page.bounds().map_err(err("Page size"))?;
    let (w, h, rgb) = render_page(doc, page_no, OCR_SCALE)?;
    let words = crate::ocr::recognise(&rgb, w, h)?;
    let to_pt = |x: f32, y: f32| (b.x0 + x / OCR_SCALE, b.y0 + y / OCR_SCALE);
    let mut lines = Vec::new();
    for row in words {
        let mut line: Vec<CharBox> = Vec::new();
        for word in row {
            let chars: Vec<char> = word.text.chars().collect();
            if chars.is_empty() {
                continue;
            }
            let (x0, y0) = to_pt(word.x, word.y);
            let (x1, y1) = to_pt(word.x + word.w, word.y + word.h);
            if let Some(prev) = line.last().map(|c| c.rect) {
                if x0 > prev.x1 {
                    line.push(CharBox { c: ' ', rect: Rect::new(prev.x1, y0, x0, y1) });
                } else {
                    line.push(CharBox { c: ' ', rect: Rect::new(x0, y0, x0, y1) });
                }
            }
            let cw = (x1 - x0) / chars.len() as f32;
            for (i, c) in chars.into_iter().enumerate() {
                let cx = x0 + cw * i as f32;
                line.push(CharBox { c, rect: Rect::new(cx, y0, cx + cw, y1) });
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    Ok(lines)
}

/// Page size in points.
pub fn page_size(doc: &PdfDocument, page_no: usize) -> (f32, f32) {
    doc.load_page(page_no as i32)
        .and_then(|p| p.bounds())
        .map(|b| (b.width(), b.height()))
        .unwrap_or((595.0, 842.0))
}

/// Renders a page to RGB pixels at `scale` (1.0 = 72 dpi). Returns (width, height, rgb).
pub fn render_page(doc: &PdfDocument, page_no: usize, scale: f32) -> Result<(usize, usize, Vec<u8>)> {
    let page = doc.load_page(page_no as i32).map_err(err("Could not load page"))?;
    let pix = page
        .to_pixmap(&Matrix::new_scale(scale, scale), &Colorspace::device_rgb(), false, true)
        .map_err(err("Could not render page"))?;
    let (w, h, n) = (pix.width() as usize, pix.height() as usize, pix.n() as usize);
    let samples = pix.samples();
    let stride = if h > 0 { samples.len() / h } else { 0 };
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        let row = &samples[y * stride..y * stride + w * n];
        for px in row.chunks_exact(n) {
            rgb.extend_from_slice(&px[..3]);
        }
    }
    Ok((w, h, rgb))
}

/// Builds the content-stream commands that paint the mask for one box.
/// `r` is in PDF user space (origin bottom-left).
fn mask_commands(r: Rect, style: MaskStyle, font: &str) -> String {
    let (w, h) = (r.width(), r.height());
    match style {
        // Mid grey: hides the text without being too stark.
        MaskStyle::BlackBox => format!("0.5 g {:.2} {:.2} {:.2} {:.2} re f\n", r.x0, r.y0, w, h),
        MaskStyle::Xs => {
            // Helvetica "X" is 0.667 em wide. Size the text to the box height, then
            // stretch horizontally (Tz) so the row of X's exactly fills the box.
            let size = (h * 0.75).max(1.0);
            let n = ((w / (size * 0.667)).round() as usize).max(1);
            let natural = n as f32 * size * 0.667;
            let tz = (w / natural * 100.0).clamp(10.0, 1000.0);
            let base = r.y0 + h * 0.2;
            format!(
                "1 g {:.2} {:.2} {:.2} {:.2} re f\nBT 0 g {font} {size:.2} Tf {tz:.1} Tz 1 0 0 1 {:.2} {:.2} Tm ({}) Tj ET\n",
                r.x0, r.y0, w, h, r.x0, base, "X".repeat(n)
            )
        }
    }
}

/// Removes data outside the visible page that can carry personal details: document
/// info (title/author), XMP metadata, bookmarks, attachments, scripts, tagged-PDF
/// structure (alt text), and page thumbnails.
fn scrub_hidden_data(doc: &mut PdfDocument) -> Result<()> {
    if let Ok(mut trailer) = doc.trailer() {
        let _ = trailer.dict_delete("Info");
    }
    if let Ok(mut cat) = doc.catalog() {
        for key in ["Metadata", "Outlines", "Names", "OpenAction", "AA", "StructTreeRoot", "MarkInfo", "PieceInfo", "AcroForm", "PageLabels", "Dests"] {
            let _ = cat.dict_delete(key);
        }
    }
    for i in 0..page_count(doc) {
        if let Ok(page) = doc.load_page(i as i32) {
            if let Ok(pp) = PdfPage::try_from(page) {
                let mut obj = pp.object();
                for key in ["Thumb", "PieceInfo", "Metadata", "AA", "Annots", "StructParents"] {
                    let _ = obj.dict_delete(key);
                }
            }
        }
    }
    Ok(())
}

/// Collects all boxes to mask on each page: every occurrence of every term, plus
/// hand-drawn areas. The flag is true for hand-drawn areas (always masked black).
pub fn collect_boxes(doc: &PdfDocument, terms: &[String], areas: &[Area], opts: MatchOpts) -> Vec<Vec<(Rect, bool)>> {
    let pages = page_count(doc);
    let mut boxes = vec![Vec::new(); pages];
    for (p, page_boxes) in boxes.iter_mut().enumerate() {
        let pt = page_text(doc, p);
        let pad = if pt.scanned { OCR_PAD } else { 0.0 };
        for t in terms {
            page_boxes.extend(
                find_in_lines(&pt.lines, t, opts)
                    .into_iter()
                    .map(|r| (Rect::new(r.x0 - pad, r.y0 - pad, r.x1 + pad, r.y1 + pad), false)),
            );
        }
    }
    for a in areas {
        if a.page < pages {
            boxes[a.page].push((a.rect, true));
        }
    }
    boxes
}

/// v0.1.7: Pull a redaction rectangle's top/bottom edge back so it does not slice through a
/// text line it covers less than half of. MuPDF's apply_redactions removes every glyph a
/// redaction touches, so a full-width box that dips a point or two into the next row would
/// delete that whole row's text — and, since the mask is only painted where the box is, the
/// row is left blank with no mask over it (it shows the document's own background). A line the
/// box covers at least halfway is taken in whole; one it only clips is left out. Boxes over an
/// image or signature (no text lines under the edge) are unchanged, so those still wipe fully.
fn clamp_to_lines(r: Rect, lines: &[Vec<CharBox>]) -> Rect {
    let (mut y0, mut y1) = (r.y0, r.y1);
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (mut ly0, mut ly1, mut lx0, mut lx1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for cb in line {
            ly0 = ly0.min(cb.rect.y0);
            ly1 = ly1.max(cb.rect.y1);
            lx0 = lx0.min(cb.rect.x0);
            lx1 = lx1.max(cb.rect.x1);
        }
        let h = ly1 - ly0;
        if h <= 0.0 || lx1 <= r.x0 || lx0 >= r.x1 {
            continue; // no height, or no horizontal overlap with the box
        }
        if ly0 < y1 && y1 < ly1 {
            // the box's bottom edge cuts through this line
            y1 = if (y1 - ly0) / h >= 0.5 { ly1 } else { ly0 };
        }
        if ly0 < y0 && y0 < ly1 {
            // the box's top edge cuts through this line
            y0 = if (ly1 - y0) / h >= 0.5 { ly0 } else { ly1 };
        }
    }
    if y1 <= y0 {
        r
    } else {
        Rect::new(r.x0, y0, r.x1, y1)
    }
}

/// Redacts `input` (PDF bytes) and writes the result to `output_path`.
/// Returns the number of boxes masked.
pub fn redact(input: &[u8], output_path: &str, terms: &[String], areas: &[Area], style: MaskStyle, opts: MatchOpts) -> Result<usize> {
    let mut doc = open_flattened(input)?;
    let boxes = collect_boxes(&doc, terms, areas, opts);
    let mut total = 0;

    for (p, page_rects) in boxes.iter().enumerate() {
        if page_rects.is_empty() {
            continue;
        }
        // v0.1.7: fit every box to the text lines under it, so a box drawn a little too tall
        // can't reach into and delete the next row's text.
        let lines = page_lines(&doc, p);
        let rects: Vec<(Rect, bool)> = page_rects.iter().map(|(r, a)| (clamp_to_lines(*r, &lines), *a)).collect();
        let page = doc.load_page(p as i32).map_err(err("Could not load page"))?;
        let mut pp = PdfPage::try_from(page).map_err(err("Not a PDF page"))?;

        // 1. True redaction: remove text and wipe image pixels under each box.
        //    Hand-drawn boxes (signatures, logos) go first and also remove any drawn line
        //    they touch, so a signature's flourish running past the box doesn't survive.
        //    Text matches only remove drawn lines they fully cover, so table rules next to
        //    a masked name are kept.
        for (pass_areas, line_art) in [(true, PdfRedactLineArtMethod::RemoveIfTouched), (false, PdfRedactLineArtMethod::RemoveIfCovered)] {
            let mut any = false;
            for (r, area) in &rects {
                if *area != pass_areas {
                    continue;
                }
                // v0.1.7: no outward padding — the box is already fitted to its text lines,
                // and a +0.5 pad here is exactly what used to tip into the next row.
                pp.add_redact_annotation(*r).map_err(err("Could not mark area for redaction"))?;
                any = true;
            }
            if any {
                let opts = PdfRedactOptions { black_boxes: false, line_art, ..PdfRedactOptions::pymupdf_default() };
                pp.apply_redactions_with_options(opts).map_err(err("Redaction failed"))?;
            }
        }

        // 2. Paint the mask on top, in PDF coordinates.
        let to_pdf = pp.ctm().map_err(err("Page transform"))?.invert().ok_or("Page transform cannot be inverted")?;
        let mut cmds = String::from("q\n");
        let font = if style == MaskStyle::Xs && rects.iter().any(|(_, area)| !area) {
            let (name, _, _) = pp
                .insert_font(&mut doc, &mupdf::pdf::InsertFontOptions::new("helv"))
                .map_err(err("Could not add font"))?;
            name
        } else {
            String::new()
        };
        for (r, area) in &rects {
            let pr = r.transform(&to_pdf);
            let st = if *area { MaskStyle::BlackBox } else { style };
            cmds.push_str(&mask_commands(pr, st, &font));
            total += 1;
        }
        cmds.push_str("Q\n");
        pp.wrap_contents(&mut doc).map_err(err("Could not prepare page"))?;
        pp.insert_contents(&mut doc, cmds.as_bytes(), true).map_err(err("Could not draw mask"))?;
    }

    scrub_hidden_data(&mut doc)?;

    let mut wo = PdfWriteOptions::default();
    wo.set_garbage_level(4).set_clean(true).set_sanitize(true).set_compress(true);
    doc.save_with_options(output_path, wo).map_err(err("Could not save PDF"))?;
    Ok(total)
}

/// Re-opens a redacted file and checks none of the terms can still be found in its
/// text (matched the same way as when redacting). Scanned pages are re-read with OCR.
pub fn check(output_path: &str, terms: &[String], opts: MatchOpts) -> Result<CheckReport> {
    let bytes = std::fs::read(output_path).map_err(err("Could not reread output"))?;
    let doc = PdfDocument::from_bytes(&bytes).map_err(err("Could not reopen output"))?;
    let pages = page_count(&doc);
    let texts: Vec<PageText> = (0..pages).map(|p| page_text(&doc, p)).collect();
    let unchecked = texts.iter().enumerate().filter(|(_, t)| t.ocr_error.is_some()).map(|(i, _)| i + 1).collect();
    let mut report = CheckReport { pages, unchecked, ..Default::default() };
    for t in terms {
        let n: usize = texts.iter().map(|pt| find_in_lines(&pt.lines, t, opts).len()).sum();
        if n > 0 {
            report.leaks.push((t.clone(), n));
        }
    }
    Ok(report)
}

/// Suggested output name: "report.pdf" -> "report_REDACTED.pdf".
pub fn default_output_name(input: &std::path::Path) -> std::path::PathBuf {
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    input.with_file_name(format!("{stem}_REDACTED.pdf"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, y: f32) -> Vec<CharBox> {
        text.chars()
            .enumerate()
            .map(|(i, c)| CharBox { c, rect: Rect::new(i as f32 * 6.0, y, i as f32 * 6.0 + 6.0, y + 10.0) })
            .collect()
    }

    #[test]
    fn odd_spaces_capitals_and_line_breaks() {
        // Spaces stored as U+FFFD (as in the screenshot), and a no-break space.
        let lines = vec![
            line("Name:\u{FFFD}Mr\u{FFFD}Ian\u{FFFD}Grierson", 0.0),
            line("Crows\u{FFFD}Nest\u{00A0}Medical Practice", 20.0),
            line("1a/375 Pacific Highway", 40.0),
            line("GRIERSON, IAN", 60.0),
        ];
        let any_case = MatchOpts { match_case: false, whole_words: true };
        assert_eq!(find_in_lines(&lines, "Name: Mr Ian Grierson", MatchOpts::default()).len(), 1);
        assert_eq!(find_in_lines(&lines, "Name:\u{FFFD}Mr\u{FFFD}Ian\u{FFFD}Grierson", MatchOpts::default()).len(), 1);
        assert_eq!(find_in_lines(&lines, "grierson", any_case).len(), 2);
        assert_eq!(find_in_lines(&lines, "Crows Nest Medical Practice", MatchOpts::default()).len(), 1);
        // A phrase running onto the next line gives one box per line.
        assert_eq!(find_in_lines(&lines, "Medical Practice 1a/375", MatchOpts::default()).len(), 2);
        // Match case on (default): "Grierson" does not match "GRIERSON".
        assert_eq!(find_in_lines(&lines, "Grierson", MatchOpts::default()).len(), 1);
        assert_eq!(clean_text("Name:\u{FFFD}Mr\u{FFFD}\u{FFFD}Ian"), "Name: Mr Ian");
    }

    #[test]
    fn whole_words_and_case() {
        let lines = vec![line("Ian lives in Australia. An Australian, IAN GRIERSON.", 0.0), line("Brian, Ian's son; Ian.", 20.0)];
        let def = MatchOpts::default();
        let any_case = MatchOpts { match_case: false, whole_words: true };
        let part = MatchOpts { match_case: false, whole_words: false };
        // "Ian" alone, "Ian's", "Ian." -- not Australian, not Brian, not IAN (case).
        assert_eq!(find_in_lines(&lines, "Ian", def).len(), 3);
        assert_eq!(find_in_lines(&lines, "IAN", def).len(), 1);
        assert_eq!(find_in_lines(&lines, "Ian", any_case).len(), 4);
        assert_eq!(find_in_lines(&lines, "Ian", part).len(), 6);
    }

    /// v0.1.7: a box that dips into the next row only a little must not take that row in,
    /// or redaction would delete its text with no mask over it.
    #[test]
    fn redaction_box_does_not_bleed_into_next_row() {
        let lines = vec![line("ROWA", 0.0), line("ROWB", 18.0)]; // A: y 0..10, B: y 18..28
        // Dips 2pt into ROWB (covers 20% of it): ROWB left out, bottom pulled to its top.
        let c = clamp_to_lines(Rect::new(0.0, 0.0, 100.0, 20.0), &lines);
        assert!((c.y1 - 18.0).abs() < 0.01, "bottom should pull up to ROWB top, got {}", c.y1);
        // Covers 60% of ROWB: taken in whole, bottom extended to its bottom.
        let c = clamp_to_lines(Rect::new(0.0, 0.0, 100.0, 24.0), &lines);
        assert!((c.y1 - 28.0).abs() < 0.01, "bottom should extend to ROWB bottom, got {}", c.y1);
        // A box clear of all text (e.g. over a signature) is left exactly as drawn.
        let c = clamp_to_lines(Rect::new(0.0, 40.0, 100.0, 60.0), &lines);
        assert!((c.y0 - 40.0).abs() < 0.01 && (c.y1 - 60.0).abs() < 0.01);
    }
}
