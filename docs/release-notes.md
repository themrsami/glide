Glide is a fast file manager for Windows. This release is about photos: you can now change the text in a picture and retouch it.

**Download `Glide-Setup-0.15.0.exe` below and open it.** It installs for your account only and needs no administrator rights. If you have Glide already, it is updated and your settings stay.

### New in 0.15.0
- **Change the text in a picture:** open it, press T, click a line and type. The new text keeps the place, size, colour and a font like the old one, and what was behind the old letters is filled in.
- **Urdu in pictures** is read too, on your PC. Printed Naskh is read well, Nastaliq with mistakes, so check the line before you save.
- **Retouch** in the photo editor (H): brushes that heal spots and scratches, clone, lighten, darken, blur, bring out or take away colour, and fix red eyes.
- The photo editor's buttons stay on one line in small windows.

### Fixed
- Saving a picture could leave it as `NAME new.png` when another program opened the new file at that moment. It now always gets its own name. If this happened to you, the picture is still in its folder under that name, and the old version is in the Recycle Bin.

### If Windows shows a warning
Glide is not signed yet, so SmartScreen may say "Unknown publisher". You can check the file before you open it:
- Compare its SHA-256 with `SHA256SUMS.txt`: `Get-FileHash .\Glide-Setup-0.15.0.exe`
- Prove that GitHub built it from this code: `gh attestation verify Glide-Setup-0.15.0.exe --repo themrsami/glide`

Please report problems under Issues.