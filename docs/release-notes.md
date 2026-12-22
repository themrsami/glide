The first public release of Glide, a fast file manager for Windows.

**Download `Glide-Setup-0.14.0.exe` below and open it.** It installs for your account only and needs no administrator rights.

### New in 0.14.0
- Glide has its own installer and uninstaller. Removing Glide gives folders back to File Explorer and asks whether to keep your settings.
- A new icon, and a calmer look: what is selected is shown by its background, without lines.
- "Open folder" in other programs no longer flashes a File Explorer window first.
- Glide opens with the tab in view, the others load behind it, and a folder that is already open is not opened twice.

### If Windows shows a warning
Glide is not signed yet, so SmartScreen may say "Unknown publisher". You can check the file before you open it:
- Compare its SHA-256 with `SHA256SUMS.txt`: `Get-FileHash .\Glide-Setup-0.14.0.exe`
- Prove that GitHub built it from this code: `gh attestation verify Glide-Setup-0.14.0.exe --repo themrsami/glide`

Please report problems under Issues.