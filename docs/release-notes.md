Glide is a fast file manager for Windows. This release brings what File Explorer still had and Glide did not, and shows files other programs point at without any wait.
**Download `Glide-Setup-0.18.3.exe` below and open it.** It installs for your account only and needs no administrator rights. If you have Glide already, it is updated and your settings stay.

### New
- **Folders in the sidebar unfold,** Windows' libraries can be shown, and pinned folders change places when dragged. The address remembers folders seen lately, and the start page lists those used most.
- **More views and columns:** List, Tiles and Content; columns for dates, dimensions, length, artist, camera and more. Headings can be dragged, fitted and filtered, and search results sorted.
- **Phones and cameras** on a USB cable, with copying both ways.
- **An answer for each file** when names are taken, with both files side by side. Too little room on a drive is said before copying.
- Drives appear and leave by themselves, can be renamed, and USB disks have Eject too.
- OneDrive marks, photos shown on folders, folder icons of your own, boxes to tick, Windows' Share, a menu when dragging with the right button, F11 for full screen.
- Windows open where they were. Changing the type of a file asks first. Screen readers hear what each item is.

### Fixed
- "Show in folder" in browsers and other programs could take 20 seconds and select nothing. It now takes less than a tenth of a second.
- Undo takes back exactly what its button says, and says why when it can't.
- The search index is kept between starts, so search works right away.
- Folders keep up while thousands of files change.
- The search index takes less than half the memory.
- A folder asked for while Glide is starting always opens, and in one window.
- PDF, Word, tables, Markdown, code and slides show a scrollbar, and so do long lists and dialogs.
- In a document opened with a double click, Space goes on by a page, Home and End work, and Left and Right no longer jump to another file. Quick look with Space is as it was.
- Ctrl+F finds words in Word and Markdown too.
- A PDF opens again at the exact place and zoom it was left at.
- Holding Space over a text file can no longer type into it.
- The storage of a phone opens. Glide asked to unlock the phone even when it was unlocked.
### If Windows shows a warning
Glide is not signed yet, so SmartScreen may say "Unknown publisher". You can check the file before you open it:
- Compare its SHA-256 with `SHA256SUMS.txt`: `Get-FileHash .\Glide-Setup-0.18.3.exe`
- Prove that GitHub built it from this code: `gh attestation verify Glide-Setup-0.18.3.exe --repo themrsami/glide`

Please report problems under Issues.
