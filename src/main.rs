// REDACTER: mask personal details in a PDF before giving it to an AI.
// Drag over text to add it as a term; every occurrence on every page is highlighted
// yellow; saving writes a copy with the text truly removed and masked.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod ocr;

use eframe::egui::{self, Color32, Pos2, Rect as ERect, Sense, Stroke, TextureHandle, Vec2};
use engine::{Area, CharBox, MaskStyle, MatchOpts};
use mupdf::pdf::PdfDocument;
use mupdf::Rect;
use std::path::{Path, PathBuf};

const VERSION: &str = env!("CARGO_PKG_VERSION");
// Light highlighter yellow: text underneath stays easy to read.
const YELLOW: Color32 = Color32::from_rgba_unmultiplied_const(255, 225, 0, 80);
const SELECT: Color32 = Color32::from_rgba_unmultiplied_const(70, 140, 255, 70);

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s == "--cli").unwrap_or(false) {
        attach_console();
        std::process::exit(run_cli(&args[2..]));
    }
    let initial = args.get(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 900.0])
            .with_title(format!("REDACTER v{VERSION}")),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "REDACTER",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            // Dark background: always white text, never grey.
            cc.egui_ctx.all_styles_mut(|s| s.visuals.override_text_color = Some(Color32::WHITE));
            let mut app = App::default();
            if let Some(p) = initial {
                app.open(&p);
            }
            Ok(Box::new(app))
        }),
    );
}

#[cfg(windows)]
fn attach_console() {
    unsafe extern "system" {
        fn AttachConsole(pid: u32) -> i32;
    }
    unsafe {
        AttachConsole(u32::MAX);
    }
}
#[cfg(not(windows))]
fn attach_console() {}

/// redacter --cli <input.pdf> <output.pdf> [--x] [--any-case] [--part-words] [--term TEXT]... [--terms list.txt] [--area PAGE,X0,Y0,X1,Y1]...
fn run_cli(args: &[String]) -> i32 {
    let mut pos = Vec::new();
    let mut terms = Vec::new();
    let mut areas = Vec::new();
    let mut style = MaskStyle::BlackBox;
    let mut opts = MatchOpts::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--x" => style = MaskStyle::Xs,
            "--any-case" => opts.match_case = false,
            "--part-words" => opts.whole_words = false,
            "--term" => {
                i += 1;
                if let Some(t) = args.get(i) {
                    terms.push(t.clone());
                }
            }
            "--area" => {
                // --area PAGE,X0,Y0,X1,Y1  (page from 1, points from top-left)
                i += 1;
                let v: Vec<f32> = args.get(i).map(|a| a.split(',').filter_map(|n| n.trim().parse().ok()).collect()).unwrap_or_default();
                if v.len() == 5 && v[0] >= 1.0 {
                    areas.push(Area { page: v[0] as usize - 1, rect: Rect::new(v[1], v[2], v[3], v[4]) });
                }
            }
            "--terms" => {
                i += 1;
                if let Some(f) = args.get(i) {
                    terms.extend(read_terms(Path::new(f)));
                }
            }
            other => pos.push(other.to_string()),
        }
        i += 1;
    }
    if pos.len() != 2 || (terms.is_empty() && areas.is_empty()) {
        eprintln!("Usage: redacter --cli <input.pdf> <output.pdf> [--x] [--any-case] [--part-words] [--term TEXT]... [--terms list.txt] [--area PAGE,X0,Y0,X1,Y1]...");
        return 2;
    }
    let bytes = match std::fs::read(&pos[0]) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("Cannot read {}: {e}", pos[0]);
            return 1;
        }
    };
    match engine::redact(&bytes, &pos[1], &terms, &areas, style, opts).and_then(|n| engine::check(&pos[1], &terms, opts).map(|r| (n, r))) {
        Ok((n, report)) => {
            println!("Masked {n} box(es) across {} page(s) -> {}", report.pages, pos[1]);
            if !report.unchecked.is_empty() {
                println!("NOTE: scanned page(s) {:?} could not be re-read to check them.", report.unchecked);
            }
            if report.leaks.is_empty() {
                println!("Check passed: none of the {} term(s) can be found in the output.", terms.len());
                0
            } else {
                for (t, c) in &report.leaks {
                    println!("WARNING: \"{t}\" still found {c} time(s)");
                }
                3
            }
        }
        Err(e) => {
            eprintln!("Error: {e}");
            1
        }
    }
}

fn read_terms(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect())
        .unwrap_or_default()
}

struct PageView {
    size: (f32, f32),
    lines: Vec<Vec<CharBox>>,
    texture: Option<TextureHandle>,
    texture_zoom: f32,
    hits: Vec<(usize, Rect)>, // (term index, box)
    paint: Vec<Rect>,         // highlight boxes as drawn: one height per line, overlaps merged
    scanned: bool,            // no text of its own; text was read by OCR
}

struct Drag {
    page: usize,
    start: Pos2, // page coordinates
    now: Pos2,
    area: bool,
}

struct App {
    path: Option<PathBuf>,
    bytes: Vec<u8>,
    doc: Option<PdfDocument>,
    pages: Vec<PageView>,
    terms: Vec<String>,
    areas: Vec<Area>,
    style: MaskStyle,
    split_words: bool,
    box_mode: bool,
    opts: MatchOpts,
    zoom: f32,
    new_term: String,
    drag: Option<Drag>,
    status: String,
    status_bad: bool,
}

impl Default for App {
    fn default() -> Self {
        Self {
            path: None,
            bytes: Vec::new(),
            doc: None,
            pages: Vec::new(),
            terms: Vec::new(),
            areas: Vec::new(),
            style: MaskStyle::BlackBox,
            split_words: false,
            box_mode: false,
            opts: MatchOpts::default(),
            zoom: 1.25,
            new_term: String::new(),
            drag: None,
            status: "Open a PDF to begin (Ctrl+O).".into(),
            status_bad: false,
        }
    }
}

impl App {
    fn set_status(&mut self, msg: impl Into<String>, bad: bool) {
        self.status = msg.into();
        self.status_bad = bad;
    }

    fn open(&mut self, path: &Path) {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => return self.set_status(format!("Cannot read file: {e}"), true),
        };
        match engine::open_flattened(&bytes) {
            Ok(doc) => {
                let n = engine::page_count(&doc);
                let mut ocr_errors = Vec::new();
                self.pages = (0..n)
                    .map(|p| {
                        let pt = engine::page_text(&doc, p);
                        if let Some(e) = pt.ocr_error {
                            ocr_errors.push((p + 1, e));
                        }
                        PageView {
                            size: engine::page_size(&doc, p),
                            lines: pt.lines,
                            texture: None,
                            texture_zoom: 0.0,
                            hits: Vec::new(),
                            paint: Vec::new(),
                            scanned: pt.scanned,
                        }
                    })
                    .collect();
                let scanned: Vec<usize> = (0..n).filter(|&p| self.pages[p].scanned).map(|p| p + 1).collect();
                self.doc = Some(doc);
                self.bytes = bytes;
                self.path = Some(path.to_path_buf());
                self.areas.clear();
                self.refresh_hits();
                let name = file_name(path);
                if let Some((pg, e)) = ocr_errors.first() {
                    self.set_status(
                        format!("Opened {name}. Page {pg} is a scan and text recognition failed ({e}). Use Draw box to mask by hand."),
                        true,
                    );
                } else if !scanned.is_empty() {
                    let list = scanned.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
                    self.set_status(
                        format!("Opened {name}. Scanned page(s) {list} read by text recognition: drag over text as usual, but check the highlights cover everything (recognition can misread)."),
                        false,
                    );
                } else {
                    self.set_status(format!("Opened {name} ({n} page(s)). Drag over text to mask it."), false);
                }
            }
            Err(e) => self.set_status(e, true),
        }
    }

    fn refresh_hits(&mut self) {
        if self.doc.is_none() {
            return;
        }
        for pv in self.pages.iter_mut() {
            pv.hits.clear();
            // Each line's full height, so every highlight on a line is the same height.
            let line_span: Vec<(f32, f32)> = pv
                .lines
                .iter()
                .map(|l| {
                    l.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), c| (a.min(c.rect.y0), b.max(c.rect.y1)))
                })
                .collect();
            let mut boxes: Vec<(usize, Rect)> = Vec::new();
            for (ti, t) in self.terms.iter().enumerate() {
                for (li, r) in engine::find_in_lines_by_line(&pv.lines, t, self.opts) {
                    pv.hits.push((ti, r));
                    let (y0, y1) = line_span[li];
                    boxes.push((li, Rect::new(r.x0, y0, r.x1, y1)));
                }
            }
            pv.paint = merge_boxes(boxes);
        }
    }

    fn term_count(&self, ti: usize) -> usize {
        self.pages.iter().map(|p| p.hits.iter().filter(|(i, _)| *i == ti).count()).sum()
    }

    /// Adds terms (one per selected line, or one typed). Odd spaces are tidied; a term
    /// already in the list (ignoring capitals and spacing) is skipped.
    fn add_terms(&mut self, texts: Vec<String>) {
        let mut new = Vec::new();
        for text in texts {
            let text = engine::clean_text(&text);
            if text.is_empty() {
                continue;
            }
            if self.split_words {
                for w in text.split_whitespace() {
                    let w = w.trim_matches(|c: char| !c.is_alphanumeric());
                    if w.chars().count() >= 3 && w != text {
                        new.push(w.to_string());
                    }
                }
            }
            new.push(text);
        }
        let mut added = Vec::new();
        for t in new {
            let mc = self.opts.match_case;
            let key = engine::norm_text_opt(&t, mc);
            if !self.terms.iter().chain(added.iter()).any(|x: &String| engine::norm_text_opt(x, mc) == key) {
                added.push(t);
            }
        }
        if added.is_empty() {
            return self.set_status("Already in the list.", false);
        }
        self.terms.extend(added.iter().cloned());
        self.refresh_hits();
        let first = self.terms.len() - added.len();
        let total: usize = (first..self.terms.len()).map(|ti| self.term_count(ti)).sum();
        let missing: Vec<&String> = (first..self.terms.len()).filter(|&ti| self.term_count(ti) == 0).map(|ti| &self.terms[ti]).collect();
        if missing.is_empty() {
            self.set_status(format!("Added {} term(s) — {total} match(es) highlighted.", added.len()), false);
        } else {
            self.set_status(format!("Added {} term(s) — {total} match(es). Not found on this PDF: {}", added.len(), missing.iter().map(|m| format!("\"{m}\"")).collect::<Vec<_>>().join(", ")), true);
        }
    }

    fn remove_term(&mut self, ti: usize) {
        if ti < self.terms.len() {
            let t = self.terms.remove(ti);
            self.refresh_hits();
            self.set_status(format!("Removed \"{t}\"."), false);
        }
    }

    fn save(&mut self, out: &Path) {
        if self.terms.is_empty() && self.areas.is_empty() {
            return self.set_status("Nothing to mask yet: drag over some text first.", true);
        }
        if self.path.as_deref() == Some(out) {
            return self.set_status("Choose a different file name; the original is never overwritten.", true);
        }
        let out_s = out.to_string_lossy().to_string();
        match engine::redact(&self.bytes, &out_s, &self.terms, &self.areas, self.style, self.opts)
            .and_then(|n| engine::check(&out_s, &self.terms, self.opts).map(|r| (n, r)))
        {
            Ok((n, report)) if report.leaks.is_empty() && !report.unchecked.is_empty() => self.set_status(
                format!("Saved {} — {n} box(es) masked. Scanned page(s) {:?} could not be read back to check them: look them over before sharing.", file_name(out), report.unchecked),
                true,
            ),
            Ok((n, report)) if report.leaks.is_empty() => self.set_status(
                format!("Saved {} — {n} box(es) masked. Check passed: none of the terms can be found in the saved file{}.", file_name(out), if self.pages.iter().any(|p| p.scanned) { " (scanned pages re-read with text recognition)" } else { "" }),
                false,
            ),
            Ok((_, report)) => {
                let list: Vec<String> = report.leaks.iter().map(|(t, c)| format!("\"{t}\" ×{c}")).collect();
                self.set_status(
                    format!("Saved {}, but WARNING — still found: {}. Do not share it; try adding the text as it appears there.", file_name(out), list.join(", ")),
                    true,
                )
            }
            Err(e) => self.set_status(e, true),
        }
    }

    fn batch(&mut self, files: Vec<PathBuf>) {
        if self.terms.is_empty() {
            return self.set_status("Add some terms first; they will be applied to the chosen files.", true);
        }
        let (mut ok, mut warn, mut fail) = (0, Vec::new(), Vec::new());
        for f in files {
            let out = engine::default_output_name(&f);
            let out_s = out.to_string_lossy().to_string();
            let res = std::fs::read(&f)
                .map_err(|e| e.to_string())
                .and_then(|b| engine::redact(&b, &out_s, &self.terms, &[], self.style, self.opts))
                .and_then(|_| engine::check(&out_s, &self.terms, self.opts));
            match res {
                Ok(r) if r.leaks.is_empty() => ok += 1,
                Ok(_) => warn.push(file_name(&f)),
                Err(_) => fail.push(file_name(&f)),
            }
        }
        let mut msg = format!("Batch done: {ok} file(s) saved as *_REDACTED.pdf and checked.");
        if !warn.is_empty() {
            msg += &format!(" WARNING, text still found in: {}.", warn.join(", "));
        }
        if !fail.is_empty() {
            msg += &format!(" Failed: {}.", fail.join(", "));
        }
        let bad = !warn.is_empty() || !fail.is_empty();
        self.set_status(msg, bad);
    }

    fn texture_for(&mut self, ctx: &egui::Context, p: usize) -> Option<TextureHandle> {
        let ppp = ctx.pixels_per_point();
        let want = self.zoom * ppp;
        let pv = &mut self.pages[p];
        if pv.texture.is_none() || (pv.texture_zoom - want).abs() > 0.01 {
            let doc = self.doc.as_ref()?;
            if let Ok((w, h, rgb)) = engine::render_page(doc, p, want) {
                let img = egui::ColorImage::from_rgb([w, h], &rgb);
                pv.texture = Some(ctx.load_texture(format!("page{p}"), img, egui::TextureOptions::LINEAR));
                pv.texture_zoom = want;
            }
        }
        pv.texture.clone()
    }

    /// Text under a drag box, one string per line: characters whose centre is inside the
    /// box, widened to whole words so a slightly-off drag still catches the full word.
    /// Each line becomes its own term, so an address dragged as a block is found
    /// wherever each line appears.
    fn selected_text(&self, page: usize, sel: Rect) -> (Vec<String>, Vec<Rect>) {
        let mut text = Vec::new();
        let mut boxes = Vec::new();
        for line in &self.pages[page].lines {
            let hit: Vec<usize> = (0..line.len())
                .filter(|&k| {
                    let r = line[k].rect;
                    let (cx, cy) = ((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0);
                    cx >= sel.x0 && cx <= sel.x1 && cy >= sel.y0 && cy <= sel.y1
                })
                .collect();
            let (Some(&first), Some(&last)) = (hit.first(), hit.last()) else { continue };
            let (mut a, mut b) = (first, last);
            while a > 0 && !line[a - 1].c.is_whitespace() && !line[a].c.is_whitespace() {
                a -= 1;
            }
            while b + 1 < line.len() && !line[b + 1].c.is_whitespace() && !line[b].c.is_whitespace() {
                b += 1;
            }
            let s = engine::clean_text(&line[a..=b].iter().map(|c| c.c).collect::<String>());
            // Drop punctuation hanging off the ends (e.g. a trailing comma).
            let s = s.trim().trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '.' | '(' | ')')).trim().to_string();
            if !s.is_empty() {
                boxes.extend(line[a..=b].iter().filter(|c| !c.c.is_whitespace()).map(|c| c.rect));
                text.push(s);
            }
        }
        (text, boxes)
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(format!("REDACTER v{VERSION}")).strong());
            ui.separator();
            if ui.button("📂 Open PDF…").clicked() {
                self.pick_open();
            }
            let can_save = self.doc.is_some();
            if ui.button("💾 Save redacted copy…").clicked() {
                if can_save { self.pick_save() } else { self.set_status("Open a PDF first.", true) }
            }
            if ui.button("📑 Apply terms to other PDFs…").on_hover_text("Redact several files with the current term list. Each is saved next to the original as name_REDACTED.pdf.").clicked() {
                if let Some(files) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).pick_files() {
                    self.batch(files);
                }
            }
            ui.separator();
            ui.label("Mask:");
            ui.radio_value(&mut self.style, MaskStyle::BlackBox, "Grey box");
            ui.radio_value(&mut self.style, MaskStyle::Xs, "XXXX");
            ui.separator();
            ui.toggle_value(&mut self.box_mode, "▭ Draw box")
                .on_hover_text("On: drag draws a box to mask an area (logo, signature, barcode, scanned text). Off: drag selects text. Holding Shift also draws a box.");
            ui.separator();
            let before = self.opts;
            ui.checkbox(&mut self.opts.match_case, "Match case")
                .on_hover_text("On: \"Ian\" matches only \"Ian\", not \"IAN\" (add each form you want masked). Off: capitals are ignored.");
            ui.checkbox(&mut self.opts.whole_words, "Whole words")
                .on_hover_text("On: \"Ian\" is not matched inside \"Australian\" or \"Brian\". Off: matches inside longer words too.");
            if self.opts != before {
                self.refresh_hits();
            }
            ui.separator();
            ui.checkbox(&mut self.split_words, "Also add each word")
                .on_hover_text("When you select \"John Smith\", also mask \"John\" and \"Smith\" on their own (words of 3+ letters).");
            ui.separator();
            if ui.button("−").clicked() {
                self.zoom = (self.zoom / 1.2).max(0.4);
            }
            ui.label(format!("{:.0}%", self.zoom * 100.0));
            if ui.button("+").clicked() {
                self.zoom = (self.zoom * 1.2).min(5.0);
            }
        });
    }

    fn pick_open(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).pick_file() {
            self.open(&p);
        }
    }

    fn pick_save(&mut self) {
        let Some(src) = self.path.clone() else { return };
        let def = engine::default_output_name(&src);
        let mut dlg = rfd::FileDialog::new().add_filter("PDF", &["pdf"]);
        if let Some(dir) = def.parent() {
            dlg = dlg.set_directory(dir);
        }
        if let Some(name) = def.file_name() {
            dlg = dlg.set_file_name(name.to_string_lossy());
        }
        if let Some(out) = dlg.save_file() {
            self.save(&out);
        }
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Text to mask");
        ui.label("Drag over text on the page to add it. Matching follows Match case and Whole words in the toolbar.");
        ui.add_space(4.0);
        ui.label("Or type text to mask:");
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.new_term).desired_width(ui.available_width() - 60.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Add").clicked() || enter {
                let t = std::mem::take(&mut self.new_term);
                self.add_terms(vec![t]);
            }
        });
        ui.add_space(6.0);
        let mut remove = None;
        egui::ScrollArea::vertical().id_salt("terms").max_height(ui.available_height() - 140.0).show(ui, |ui| {
            for ti in 0..self.terms.len() {
                let n = self.term_count(ti);
                ui.horizontal(|ui| {
                    if ui.small_button("✕").on_hover_text("Remove").clicked() {
                        remove = Some(ti);
                    }
                    // Count first so it stays visible; long terms are cut short with "…".
                    let label = format!("({n})  {}", self.terms[ti]);
                    let text = if n == 0 {
                        egui::RichText::new(label).color(Color32::from_rgb(255, 170, 120))
                    } else {
                        egui::RichText::new(label)
                    };
                    let hover = if n == 0 {
                        format!("{}\n\nNot found in this PDF (it may still be found in others).", self.terms[ti])
                    } else {
                        self.terms[ti].clone()
                    };
                    ui.add(egui::Label::new(text).truncate()).on_hover_text(hover);
                });
            }
            if !self.areas.is_empty() {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(format!("{} hand-drawn box(es)", self.areas.len()));
                    if ui.small_button("Clear").clicked() {
                        self.areas.clear();
                    }
                });
            }
        });
        if let Some(ti) = remove {
            self.remove_term(ti);
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Load list…").on_hover_text("Load terms from a .txt file, one per line.").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("Text", &["txt"]).pick_file() {
                    let before = self.terms.len();
                    let split = std::mem::replace(&mut self.split_words, false);
                    self.add_terms(read_terms(&p));
                    self.split_words = split;
                    let added = self.terms.len() - before;
                    self.set_status(format!("Loaded {added} new term(s) from {}.", file_name(&p)), false);
                }
            }
            if ui.button("Save list…").clicked() && !self.terms.is_empty() {
                if let Some(p) = rfd::FileDialog::new().add_filter("Text", &["txt"]).set_file_name("terms.txt").save_file() {
                    let body = self.terms.join("\n") + "\n";
                    match std::fs::write(&p, body) {
                        Ok(_) => self.set_status(format!("Saved term list to {}.", file_name(&p)), false),
                        Err(e) => self.set_status(format!("Could not save list: {e}"), true),
                    }
                }
            }
            if ui.button("Clear all").clicked() {
                self.terms.clear();
                self.areas.clear();
                self.refresh_hits();
            }
        });
        ui.add_space(6.0);
        ui.label("Draw box (or Shift+drag): mask an area such as a logo, signature or barcode.");
        ui.label("Right-click a highlight: remove it.");
    }

    fn pages_view(&mut self, ui: &mut egui::Ui) {
        if self.doc.is_none() {
            ui.centered_and_justified(|ui| ui.label("Open a PDF (Ctrl+O), or drop one onto this window."));
            return;
        }
        let ctx = ui.ctx().clone();
        let zoom = self.zoom;
        egui::ScrollArea::both().auto_shrink([false; 2]).show(ui, |ui| {
            for p in 0..self.pages.len() {
                let (w, h) = self.pages[p].size;
                let size = Vec2::new(w * zoom, h * zoom);
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
                if !ui.is_rect_visible(rect) {
                    ui.add_space(12.0);
                    continue;
                }
                if let Some(tex) = self.texture_for(&ctx, p) {
                    ui.painter().image(tex.id(), rect, ERect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                let to_screen = |r: &Rect| {
                    ERect::from_min_max(
                        Pos2::new(rect.min.x + r.x0 * zoom, rect.min.y + r.y0 * zoom),
                        Pos2::new(rect.min.x + r.x1 * zoom, rect.min.y + r.y1 * zoom),
                    )
                };
                let to_page = |pos: Pos2| Pos2::new((pos.x - rect.min.x) / zoom, (pos.y - rect.min.y) / zoom);

                // Highlights for every match of every term, and hand-drawn areas.
                for r in &self.pages[p].paint {
                    ui.painter().rect_filled(to_screen(r).expand2(Vec2::new(1.0, 0.5)), 1.5, YELLOW);
                }
                for a in self.areas.iter().filter(|a| a.page == p) {
                    let sr = to_screen(&a.rect);
                    ui.painter().rect_filled(sr, 0.0, YELLOW);
                    ui.painter().rect_stroke(sr, 0.0, Stroke::new(1.5, Color32::from_rgb(230, 140, 0)), egui::StrokeKind::Inside);
                }

                // Dragging: select text, or (with Shift) draw an area.
                if resp.drag_started() {
                    // Start from where the button went down, not where the drag was recognised.
                    let origin = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
                    if let Some(pos) = origin {
                        let shift = ui.input(|i| i.modifiers.shift) || self.box_mode;
                        let pp = to_page(pos);
                        self.drag = Some(Drag { page: p, start: pp, now: pp, area: shift });
                    }
                }
                if resp.dragged() {
                    if let (Some(pos), Some(d)) = (resp.interact_pointer_pos(), self.drag.as_mut()) {
                        if d.page == p {
                            d.now = to_page(pos);
                        }
                    }
                }
                if let Some(d) = self.drag.as_ref().filter(|d| d.page == p) {
                    let sel = Rect::new(d.start.x.min(d.now.x), d.start.y.min(d.now.y), d.start.x.max(d.now.x), d.start.y.max(d.now.y));
                    if d.area {
                        ui.painter().rect_stroke(to_screen(&sel), 0.0, Stroke::new(1.5, Color32::from_rgb(230, 140, 0)), egui::StrokeKind::Inside);
                    } else {
                        let (_, boxes) = self.selected_text(p, sel);
                        for b in &boxes {
                            ui.painter().rect_filled(to_screen(b), 0.0, SELECT);
                        }
                        ui.painter().rect_stroke(to_screen(&sel), 0.0, Stroke::new(1.0, Color32::from_rgb(90, 150, 220)), egui::StrokeKind::Inside);
                    }
                }
                if resp.drag_stopped() {
                    if let Some(d) = self.drag.take().filter(|d| d.page == p) {
                        let sel = Rect::new(d.start.x.min(d.now.x), d.start.y.min(d.now.y), d.start.x.max(d.now.x), d.start.y.max(d.now.y));
                        if d.area {
                            if sel.width() > 3.0 && sel.height() > 3.0 {
                                self.areas.push(Area { page: p, rect: sel });
                                self.set_status("Area added.", false);
                            }
                        } else {
                            let (lines, _) = self.selected_text(p, sel);
                            if lines.is_empty() {
                                self.set_status("No text there. Turn on Draw box (or hold Shift) to mask an area instead.", true);
                            } else {
                                self.add_terms(lines);
                            }
                        }
                    }
                }

                // Right-click a highlight or area to remove it.
                if resp.secondary_clicked() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let pp = to_page(pos);
                        let inside = |r: &Rect| pp.x >= r.x0 - 1.0 && pp.x <= r.x1 + 1.0 && pp.y >= r.y0 - 1.0 && pp.y <= r.y1 + 1.0;
                        if let Some(ai) = self.areas.iter().position(|a| a.page == p && inside(&a.rect)) {
                            self.areas.remove(ai);
                            self.set_status("Area removed.", false);
                        } else if let Some(&(ti, _)) = self.pages[p].hits.iter().find(|(_, r)| inside(r)) {
                            self.remove_term(ti);
                        }
                    }
                }
                ui.add_space(12.0);
            }
        });
    }
}

/// Merges highlight boxes on the same line that overlap or nearly touch, so each
/// spot is painted once (overlapping translucent boxes would look darker).
fn merge_boxes(mut boxes: Vec<(usize, Rect)>) -> Vec<Rect> {
    boxes.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.x0.total_cmp(&b.1.x0)));
    let mut out: Vec<(usize, Rect)> = Vec::new();
    for (li, r) in boxes {
        if let Some((pl, pr)) = out.last_mut() {
            if *pl == li && r.x0 <= pr.x1 + 1.5 {
                *pr = Rect::new(pr.x0.min(r.x0), pr.y0.min(r.y0), pr.x1.max(r.x1), pr.y1.max(r.y1));
                continue;
            }
        }
        out.push((li, r));
    }
    out.into_iter().map(|(_, r)| r).collect()
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Keyboard shortcuts and drag-and-drop of a PDF onto the window.
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::O)) {
            self.pick_open();
        }
        if self.doc.is_some() && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            self.pick_save();
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| !p.as_os_str().is_empty()));
        if let Some(p) = dropped {
            self.open(&p);
        }

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(4.0);
            self.toolbar(ui);
            ui.add_space(4.0);
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            let color = if self.status_bad { Color32::from_rgb(255, 150, 110) } else { Color32::WHITE };
            ui.label(egui::RichText::new(&self.status).color(color));
        });
        egui::Panel::right("terms").resizable(true).default_size(320.0).min_size(220.0).max_size(600.0).show(ui, |ui| self.side_panel(ui));
        egui::CentralPanel::default().show(ui, |ui| self.pages_view(ui));
    }
}
