Glide is a fast file manager for Windows. This release has a new, softer look, a PDF editor that works like the photo editor, and AI chats that stay.

**Download `Glide-Setup-0.16.0.exe` below and open it.** It installs for your account only and needs no administrator rights. If you have Glide already, it is updated and your settings stay.

### New in 0.16.0
- **A new look:** soft raised and pressed shapes, in light and dark, and just as quick.
- **Edit a PDF page like a photo:** open a PDF, press E and choose "Like a photo". Change the text of scans and pictures, Urdu too, heal, clone, remove, hide and draw. The saved page is a picture at 300 dots to the inch; the other pages stay as they are.
- **AI chats stay:** on this PC, encrypted. The clock in the Ask AI panel lists them, to go on with one or delete it.
- **Earlier versions are easier to find and clean:** right-click a file to see what changed, save a copy, bring a version back or delete it. The settings show how much room they take and can delete all of them.
- **Tabs have the same width**, whatever the folder is called.

### Fixed
- Tall pictures no longer stick out of their row in the list.
- The search field no longer squeezes the address in small windows.

### If Windows shows a warning
Glide is not signed yet, so SmartScreen may say "Unknown publisher". You can check the file before you open it:
- Compare its SHA-256 with `SHA256SUMS.txt`: `Get-FileHash .\Glide-Setup-0.16.0.exe`
- Prove that GitHub built it from this code: `gh attestation verify Glide-Setup-0.16.0.exe --repo themrsami/glide`

Please report problems under Issues.
