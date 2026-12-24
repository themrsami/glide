<p align="center"><img src="icon.svg" width="112" alt=""></p>
<h1 align="center">Glide</h1>
<p align="center">A fast, beautiful file manager for Windows.<br>Copies 20,000 small files about 12 times faster than File Explorer.</p>
<p align="center"><a href="https://github.com/themrsami/glide/releases/latest"><b>Download for Windows</b></a> · <a href="#features">Features</a> · <a href="docs/guide.md">Guide</a> · <a href="#shortcuts">Shortcuts</a> · <a href="#privacy">Privacy</a></p>

![A short tour of Glide](docs/images/tour.gif)

## Fast, and measured

| Copy 20,000 small files (231 MB) | Time |
|---|---|
| File Explorer | 48.6 to 51 s |
| robocopy /MT:32 | 4.8 to 5.4 s |
| **Glide** | **3.6 to 4.2 s** |

One PC, NVMe SSD, Defender on. Explorer was timed in a separate run. With one or two huge files the drive is the limit, so the gain there is small. Try it on yours with `bench\bench.ps1`.

Searching 2.5 million names takes 3 to 20 ms, and deleting 10,000 files for good takes half a second.

## Features

[Speed and safety](#speed-and-safety) · [Getting around](#getting-around) · [Search](#search) · [Viewers](#viewers) · [PDF](#pdf) · [Photos and video](#photos-and-video) · [Disk space](#disk-space) · [Everyday tools](#everyday-tools) · [Ask AI](#ask-ai) · [For developers](#for-developers) · [Part of Windows](#part-of-windows)

### Speed and safety

- **Fast copy, move and delete:** many small files at the same time, on all cores.
- **Checked copies:** turn it on, and every copy is read back and compared. When moving, the original is only deleted after that.
- **Goes on after a crash:** a copy cut off by a crash or power cut continues, without copying again what already arrived.
- **Undo and redo:** for everything except permanent deletes.
- **Earlier versions:** changes to documents, code and other files up to 25 MB in Documents and Desktop are kept, whichever program made them. Deleted ones can come back too.

### Getting around

- **Tabs:** pin them, drag them into order, reopen closed ones.
- **Split view:** two folders side by side.
- **Workspaces:** keep a set of tabs and split views under a name.
- **Command box:** Ctrl+K runs any action or jumps to a folder.
- **Quick look and preview pane:** press Space, or keep the preview open beside the list.
- **Icons or details:** from a plain list to extra large thumbnails, made on many cores.
- **Light and dark**, with accent colours.

![Split view in dark mode](docs/images/split-dark.png)

![The command box](docs/images/commands.png)

### Search

- **The whole PC in milliseconds:** filter by type, size or date, like `kind:image size:>10mb date:week`.
- **Text inside files:** code, Word, Excel, PowerPoint, OpenDocument, EPUB, RTF and PDF.
- **Words in photos:** read in the background, and kept on your PC.
- **Saved searches:** stay in the sidebar like folders.

### Viewers

- **Open without another program:** photos, video, music, PDF, Markdown, Word, Excel, CSV, PowerPoint, code, archives and fonts.
- **Look inside archives:** ZIP, 7z, RAR and TAR, and extract them.
- **Slideshow and subtitles:** for a folder of photos, and for videos.
- **Protected files:** open ZIP, 7z, RAR, PDF and Office files with their password.

### PDF

- **Read:** find words, print, dark pages, and two pages side by side.
- **Edit:** change words, and move or delete text, pictures and drawings.
- **Write on it:** highlight, draw, add text and pictures, fill in forms, and sign with a saved signature.
- **Pages:** move, turn, delete, add, merge and split, with page numbers.
- **Watermarks:** add one, or remove one.
- **Scans:** select, copy and search their text, and save it into the file.
- **Take out:** a page as a picture, or all its photos into a folder.
- **Passwords:** protect a PDF with AES-256, or save a copy without the password you know.

### Photos and video

- **Edit photos:** crop, straighten, light and colour, drawing and text.
- **Remove:** takes something out of a photo and fills the gap from its surroundings.
- **Retouch:** brushes that heal spots and scratches, clone, lighten, darken, blur, bring out or take away colour, and fix red eyes.
- **Hide details:** blur, pixels or black, before you share a picture.
- **Change the text in a picture:** press T, click a line and type. It keeps its place, size, colour and a font like its own, and what was behind the old letters is healed.
- **Text from pictures:** copy the words out of a photo or screenshot, in Urdu too.
- **Resize and convert:** many pictures at once.
- **Video:** trim or compress, always into a new file.

### Disk space

- **Disk map:** see what fills any folder or drive.
- **What grew:** folders that got larger since last week.
- **Duplicates and similar photos:** also the same photo in another size, or sent by a messenger.
- **Clean up:** largest files, temporary files, empty folders and old build folders.

![Disk map](docs/images/disk-map.png)

### Everyday tools

- **Clipboard history:** text, links, pictures, files, code and colours, with search and pins. Encrypted on your PC.
- **Share with a phone:** scan a QR code. Both ways over your own Wi-Fi, with no app and no internet.
- **Compare and sync folders:** see the differences first, then choose the direction.
- **Shelf:** collect files from several folders, then drop them together.
- **Rename many files** with a pattern.
- **Colour tags:** mark files, and find them again from the sidebar.
- **Sorting rules:** keep a folder tidy by itself while Glide is running.
- **Small jobs:** move a selection into a new folder, or copy names and paths.
- **Checksums**, and which program is using a file.
- **ZIP with a password:** AES-256.

### Ask AI

- **Works in the open folder:** finds, reads, writes, renames and sorts files for you.
- **You stay in charge:** every change is shown and can be undone. Other folders and commands need your yes first.
- **Your choice of AI:** Claude, OpenAI, Gemini, DeepSeek, Mistral, Grok, OpenRouter and more with your own key, or Ollama and LM Studio on your PC.

![Ask AI beside a folder](docs/images/ask-ai.png)

### For developers

- **Git:** marks on changed files, the branch, and every change line by line.
- **Terminal:** PowerShell, Command Prompt or Git Bash, in the folder you are in.
- **Code editor:** with live preview, tidy formatting and Emmet.
- **SSH servers:** as ordinary folders.
- **Build folders:** find `node_modules`, `target` and `dist` with their sizes, and clear them.

![A project folder in dark mode](docs/images/list-dark.png)

### Part of Windows

- **Default file manager:** folders from Win+E, the taskbar and other programs open in Glide.
- **Faster File Explorer too:** Glide can handle Ctrl+V and Delete there.
- **Open and Save windows:** a small bar brings your Glide folders to other programs.
- **Network drives, USB drives and the Recycle Bin**, with the right-click entries of your other programs.

How each one works, and its limits, is in the [guide](docs/guide.md).

## Install

1. Download `Glide-Setup` from the [latest release](https://github.com/themrsami/glide/releases/latest).
2. Open it and choose whether folders open in Glide. No administrator rights needed.

![The Glide installer](docs/images/installer.png)

Glide needs Windows 10 or 11 with WebView2, which Windows 11 has built in. The uninstaller gives folders back to File Explorer and asks before it deletes your settings.

**Windows shows a warning?** Glide is new and not signed yet, so SmartScreen may say "Unknown publisher". You don't have to take our word for it: every release is built by GitHub from this code, comes with its SHA-256, and can be checked:

    gh attestation verify Glide-Setup-0.15.0.exe --repo themrsami/glide

## Shortcuts

The ones you know from File Explorer work. These are extra:

| Keys | Action |
|---|---|
| Ctrl+K | Run any action or jump to a folder |
| Space | Quick look |
| Ctrl+\ | Split view |
| Ctrl+Shift+F | Search text inside files |
| Ctrl+I | Ask AI |
| Ctrl+` | Terminal in this folder |
| Ctrl+B | Collect files on the shelf |
| Ctrl+Alt+V | Clipboard history |
| Ctrl+Shift+T | Reopen a closed tab |
| F2 with several selected | Rename them all with a pattern |

## Privacy

A file manager that replaces Explorer has to do things that deserve an explanation:

- **Keyboard:** Glide listens for Ctrl+V, Delete and Win+E so it can handle them in place of Explorer. The code is in [`shell.rs`](src-tauri/src/shell.rs).
- **Clipboard history:** kept on your PC, encrypted for your Windows account, without what password managers copy. You can turn it off.
- **Internet:** no account, no ads, no tracking. The only internet addresses in Glide's code are the AI providers, used when you set one up. What the AI reads goes to the provider you chose.
- **Phone sharing:** stays on your own Wi-Fi and ends when you stop it.

## Build it yourself

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) and [pnpm](https://pnpm.io).

    pnpm install
    pnpm tauri dev                         # run it
    cargo test --release -p glide-engine   # test the copy engine
    .\scripts\release.ps1                  # build the installer into .\release

To work on the interface in a browser with made-up files: `pnpm exec vite --config docs/demo/vite.config.ts`, then open `http://localhost:1460/files.html`. All pictures here were made that way.

Ideas and bug reports are welcome under [Issues](https://github.com/themrsami/glide/issues). If Glide saves you time, a star helps others find it.

## License

[MIT](LICENSE)
