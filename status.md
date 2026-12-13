# REDACTER status (13 December 2026, v0.1.7)

## Completed
- v0.1.0: engine and GUI; true redaction, hidden-data scrub, after-save check.
- v0.1.1: own matcher (U+FFFD spaces, capitals, line breaks); one term per selected line.
- v0.1.2: light, even, merged highlights.
- v0.1.3: scanned PDFs read with Windows OCR.
- v0.1.4: box mask is mid grey ("Grey box").
- v0.1.5: Match case and Whole words on by default.
- v0.1.6: Draw box removes the whole of a drawn-line signature it touches.
- v0.1.7: redaction boxes are fitted to the text lines under them (clamp_to_lines), so a box
  drawn a little too tall no longer deletes the next row's text and leave it blank. Removed the
  +0.5 pt outward pad. New test redaction_box_does_not_bleed_into_next_row.

## Awaiting Blinky (build + test)
- Build with build.ps1 and re-run on Portfolio_2158494.pdf: QPON, SUBD and SYI should now keep
  their text; the rows actually selected should still be fully redacted (text gone AND masked).
  This build is the first to include v0.1.6 (signatures) and v0.1.7 — the tested exe was v0.1.5.
- Earlier v0.1.3 OCR Windows build still wants live verification (see decisions).

## Not built
- Pages that mix real text with a scanned image only use the real text (no OCR of the image part).

## Mac version (13 December 2026): looked into, nothing changed yet
- Code is already mostly portable: Cmd+O/Cmd+S work (modifiers.command), the console attach and
  Windows OCR are behind cfg(windows), and the vendor/mupdf patch only applies to MSVC.
- Needed: a GitHub repo + Actions workflow on a Mac runner, copied from PDV (.github/workflows/build.yml,
  macos/make_app.sh, Info.plist, an icon). make_app.sh must read the version from Cargo.toml
  (REDACTER's VERSION is env!("CARGO_PKG_VERSION"), not a literal).
- Open question for Blinky: OCR on Mac. Today's non-Windows fallback calls the tesseract command,
  which a Mac won't have. Options: Apple's built-in Vision text recognition (like Windows OCR),
  or ship the first Mac build without OCR of scanned pages.
- Open question: which GitHub repo (new private yengr46/REDACTER?).
- Constraint (Blinky, 13 Dec): GitHub Actions allowance ~90% used until January. macOS runners
  count 10x on private repos, so a REDACTER Mac build now is unlikely to fit. Options put to Blinky:
  public repo (free), wait until January (Apple Silicon only, manual trigger), or build on a real Mac.
  Also noted: PDV's workflow builds Mac + Windows on every push to main, which uses minutes fast.

