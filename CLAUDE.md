# REDACTER: notes for Claude

Rust desktop app (egui/eframe 0.37 + MuPDF via the `mupdf` crate 0.8) that masks personal
details in a PDF before it is given to an AI. Started 13 November 2026.

## How it works
- `src/engine.rs`: opening (annotations and form fields are flattened into the page first, so
  their text is searchable), search, true redaction (`add_redact_annotation` +
  `apply_redactions_with_options`: text is removed from the file, not covered), drawing the mask
  (black box or a row of X's sized to the box), scrubbing hidden data (document info, XMP,
  bookmarks, attachments, scripts, tag structure, page thumbnails), saving with garbage
  collection, then `check()`: reopens the saved file and confirms no term can still be found.
- `src/main.rs`: GUI, plus a `--cli` mode used for testing.

## Build
- `.\build.ps1 -Quick` (test) or `.\build.ps1` (final). Both copy `redacter.exe` into this folder.
- Build files go to `%LOCALAPPDATA%\redacter-target`, not the network share.
- First build compiles the MuPDF C library: 10-20 minutes. Needs Visual Studio Build Tools
  (C++ / MSBuild) and LLVM (`winget install LLVM.LLVM`, for libclang). build.ps1 finds libclang.
- `mupdf` is used with `default-features = false, features = ["base14-fonts"]`. The defaults
  pull in font-kit/system fonts, tesseract, etc., which are not needed and slow the build.

## Mac version (from 13 December 2026, v0.1.8)
- Public GitHub repo yengr46/REDACTER (public so Actions minutes are free). S: stays the working copy.
- `.github/workflows/build.yml` runs only by hand (Actions > Build Mac version > Run workflow):
  builds Apple Silicon (macos-latest) and Intel (macos-15-intel, GitHub retires it late 2027),
  each running the CLI on both test PDFs (the scanned one proves OCR works); then a package job
  joins them with lipo and `macos/make_app.sh` makes one universal REDACTER-<version>.dmg
  (unsigned, ad hoc codesign).
- OCR on the Mac: `src/ocr.rs` mod mac, Apple Vision (VNRecognizeTextRequest), per-word boxes via
  boundingBoxForRange (sent with msg_send!, no binding for it), image passed as an in-memory BMP.
  Language correction is OFF (it changed a surname in the first test).
- Linux keeps the tesseract fallback for testing.

## Conventions (from S:\_ClaudeProjects\CLAUDE.md)
- Version (Cargo.toml `version`) shows top-left in the toolbar and in the title bar. Bump it
  every time a build is handed over for testing.
- Dark UI: white text only, never grey. That is why buttons are never disabled (egui greys
  disabled buttons); they explain in the status bar instead.
- Keep decisions.md (append-only) and status.md (overwrite) up to date.

## Testing
`testdata/sample_pathology_FICTIONAL.pdf` (made-up patient) and `sample_terms.txt`:
    redacter.exe --cli testdata\sample_pathology_FICTIONAL.pdf out.pdf --terms testdata\sample_terms.txt [--x] [--area PAGE,X0,Y0,X1,Y1]
`testdata/sample_pathology_SCANNED_FICTIONAL.pdf` is the same report as page images only (no
text), for testing OCR with the same term list.
