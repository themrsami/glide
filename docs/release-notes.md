Glide is a fast file manager for Windows. In this release you hold Space to see any file, in Glide, in File Explorer and on the desktop, and let go to close it.

**Download `Glide-Setup-0.17.1.exe` below and open it.** It installs for your account only and needs no administrator rights. If you have Glide already, it is updated and your settings stay.

### New
- **Hold Space to see a file.** Select a photo, video, PDF, document or folder and hold Space: it shows at once. Let go and it is gone. A short press keeps it open, and Space or Esc closes it. In a video, Space plays and pauses.
- **In File Explorer and on the desktop too,** while Glide is running. Space keeps working as usual when you type or change a name. Settings has a switch for it: Space previews in File Explorer too.
- Videos and music start by themselves in this preview.
- Folders have Quick look in the right-click menu, with their size and what is inside.

### Fixed
- Glide no longer takes the keyboard from the program you are in when it starts with Windows.

### If Windows shows a warning
Glide is not signed yet, so SmartScreen may say "Unknown publisher". You can check the file before you open it:
- Compare its SHA-256 with `SHA256SUMS.txt`: `Get-FileHash .\Glide-Setup-0.17.1.exe`
- Prove that GitHub built it from this code: `gh attestation verify Glide-Setup-0.17.1.exe --repo themrsami/glide`

Please report problems under Issues.
