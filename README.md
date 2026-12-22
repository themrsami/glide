<p align="center"><img src="icon.svg" width="112" alt=""></p>
<h1 align="center">Glide</h1>
<p align="center">A fast, beautiful file manager for Windows.<br>Copies 20,000 small files about 12 times faster than File Explorer.</p>
<p align="center"><a href="https://github.com/themrsami/glide/releases/latest"><b>Download for Windows</b></a> · <a href="docs/guide.md">Guide</a> · <a href="#shortcuts">Shortcuts</a> · <a href="#privacy">Privacy</a></p>

![A short tour of Glide](docs/images/tour.gif)

## Fast, and measured

| Copy 20,000 small files (231 MB) | Time |
|---|---|
| File Explorer | 48.6 to 51 s |
| robocopy /MT:32 | 4.8 to 5.4 s |
| **Glide** | **3.6 to 4.2 s** |

One PC, NVMe SSD, Defender on. Explorer was timed in a separate run. With one or two huge files the drive is the limit, so the gain there is small. Try it on yours with `bench\bench.ps1`.

Searching 2.5 million names takes 3 to 20 ms, and deleting 10,000 files for good takes half a second.

## What you get

**Tabs and split view.** Two folders side by side, workspaces that keep a set of tabs, and undo for everything except permanent deletes.

![Split view in dark mode](docs/images/split-dark.png)

**Every action under Ctrl+K.** Type what you want to do, or the folder you want to be in.

![The command box](docs/images/commands.png)

**See what fills your disk.** A map of any folder, what grew since last week, duplicates, similar photos and old build folders.

![Disk map](docs/images/disk-map.png)

**Ask AI, if you want it.** It works in the open folder, shows every change and can take it back. Bring your own key, or run it on your PC with Ollama or LM Studio.

![Ask AI beside a folder](docs/images/ask-ai.png)

**Made for code too.** Git marks on files, a terminal in the folder, an editor with preview, and SSH servers as ordinary folders.

![A project folder in dark mode](docs/images/list-dark.png)

**And also:** built-in viewers for photos, video, PDF, Word, Excel, PowerPoint and code · PDF editing, signing and page tools · photo editing · text inside files, scans and photos · earlier versions of your documents · clipboard history · sharing with a phone by QR code · checked copies that go on after a crash · passwords for ZIP and PDF. The [guide](docs/guide.md) has all of it.

## Install

1. Download `Glide-Setup` from the [latest release](https://github.com/themrsami/glide/releases/latest).
2. Open it and choose whether folders open in Glide. No administrator rights needed.

![The Glide installer](docs/images/installer.png)

Glide needs Windows 10 or 11 with WebView2, which Windows 11 has built in. The uninstaller gives folders back to File Explorer and asks before it deletes your settings.

**Windows shows a warning?** Glide is new and not signed yet, so SmartScreen may say "Unknown publisher". You don't have to take our word for it: every release is built by GitHub from this code, comes with its SHA-256, and can be checked:

    gh attestation verify Glide-Setup-0.14.0.exe --repo themrsami/glide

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
