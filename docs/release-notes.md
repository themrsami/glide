Glide is a fast file manager for Windows. This release fixes fields that did not take any text, the AI key among them, and gives every list, menu and box the look of Glide.

**Download `Glide-Setup-0.16.1.exe` below and open it.** It installs for your account only and needs no administrator rights. If you have Glide already, it is updated and your settings stay.

### Fixed
- **Typing works again in some fields.** Since 0.14.0 you could not type an AI key, and some SSH, password and name fields took no text. A click with the mouse now also puts the cursor where you clicked.
- The list of files with earlier versions no longer grows wider than the window, and shows which folder each file is in.

### New in 0.16.1
- **One look everywhere:** lists to choose from, tick boxes, sliders, tips, the right-click menu in text fields, the menu of the icon in the taskbar and the folder page of the installer are now Glide's own, in light and dark.

### If Windows shows a warning
Glide is not signed yet, so SmartScreen may say "Unknown publisher". You can check the file before you open it:
- Compare its SHA-256 with `SHA256SUMS.txt`: `Get-FileHash .\Glide-Setup-0.16.1.exe`
- Prove that GitHub built it from this code: `gh attestation verify Glide-Setup-0.16.1.exe --repo themrsami/glide`

Please report problems under Issues.
