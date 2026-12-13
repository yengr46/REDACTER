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

## Conventions (from S:\_ClaudeProjects\CLAUDE.md)
- Version (Cargo.toml `version`) shows top-left in the toolbar and in the title bar. Bump it
  every time a build is handed over for testing.
- Dark UI: white text only, never grey. That is why buttons are never disabled (egui greys
  disabled buttons); they explain in the status bar instead.
- Keep decisions.md (append-only) and status.md (overwrite) up to date.

## Testing
`testdata/sample_pathology_FICTIONAL.pdf` (made-up patient) and `sample_terms.txt`:
    redacter.exe --cli testdata\sample_pathology_FICTIONAL.pdf out.pdf --terms testdata\sample_terms.txt [--x] [--area PAGE,X0,Y0,X1,Y1]
