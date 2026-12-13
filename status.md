# REDACTER status (13 December 2026, v0.1.8)

## Completed
- v0.1.0 to v0.1.7: see decisions.md (redaction engine, GUI, Windows OCR, grey box, match case /
  whole words, signatures, boxes fitted to text lines).
- v0.1.8: Mac version. Public GitHub repo yengr46/REDACTER; Mac OCR with Apple's Vision (language
  correction off); manual GitHub build "Build Mac version". Apple Silicon build confirmed on
  GitHub: both sample PDFs pass, scanned one 16/16 via OCR.
- Intel added: builds and tests on GitHub's Intel Mac, then one universal .dmg for any Mac.

## Awaiting Blinky
- Download REDACTER-mac from the newest green "Build Mac version" run (universal .dmg).
- Try the .dmg on a Mac, including a real scanned PDF.
- Windows: v0.1.6 and v0.1.7 still not built/tested on Windows; build.ps1 then re-run on
  Portfolio_2158494.pdf (QPON, SUBD and SYI should keep their text). v0.1.8 changes nothing on Windows.

## Not built
- Pages that mix real text with a scanned image only use the real text (no OCR of the image part).
