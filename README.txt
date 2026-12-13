REDACTER: mask personal details in a PDF before giving it to an AI

BUILD (first time takes 10-20 minutes):
  1. One-off: Visual Studio Build Tools with "Desktop development with C++", and LLVM:
       winget install LLVM.LLVM          (then open a new PowerShell window)
  2. In this folder:  .\build.ps1 -Quick
     redacter.exe appears in this folder.

USE:
  Open a PDF (button, Ctrl+O, or drop it on the window).
  Drag over text (a name, address, Medicare number...). It and every other occurrence, on every
    page, turn yellow.
  Match case (on): "Ian" doesn't match "IAN" -- drag over each form you want masked.
  Whole words (on): "Ian" isn't matched inside "Australian" or "Brian".
  Draw box (or Shift+drag): mask an area, e.g. a logo, signature or barcode.
  Right-click a yellow highlight: remove it. Or use the X buttons in the list on the right.
  Choose Mask: Grey box or XXXX.
  Save redacted copy (Ctrl+S): writes name_REDACTED.pdf. The text is removed from the file, not
    just covered, and hidden data (title, author, bookmarks, etc.) is stripped. The saved file is
    then rechecked; the status bar says whether anything was still found.
  Save list / Load list: keep a patient's term list to reuse.
  Apply terms to other PDFs: redact a batch of files with the current list.

SCANNED PDFs:
  Pages that are pictures (scans, faxes) are read with Windows' built-in text recognition when
  the PDF is opened, then work like any other page. Recognition can misread faint text, so look
  over scanned pages before sharing, and use Draw box for anything it missed.

MAC VERSION:
  Built on GitHub, not on this PC. Go to github.com/yengr46/REDACTER > Actions >
  "Build Mac version" > Run workflow. When it finishes (green tick), open the run and download
  REDACTER-mac under Artifacts (sign in to GitHub first): a .zip holding REDACTER-<version>.dmg.
  On the Mac: open the .dmg, drag REDACTER to Applications. It isn't signed by Apple, so the first
  time: double-click it, click Done, then System Settings > Privacy & Security > Open Anyway.
  (Older macOS: right-click REDACTER > Open.) Works on Apple Silicon and Intel Macs.
  Scanned pages are read with the Mac's built-in text recognition. Shortcuts use Cmd (Cmd+O, Cmd+S).
  GitHub keeps the download for 90 days; after that, run the workflow again.
