# Glide: the full guide

A fast file manager and copier for Windows. Rust engine, Tauri interface.

## Speed

Same PC, NVMe SSD, Defender on, C: to C:. Reproduce with `bench\bench.ps1`.

| 20,000 small files (231 MB) | Time |
|---|---|
| File Explorer | 48.6 to 51 s |
| robocopy /MT:32 | 4.8 to 5.4 s |
| Glide | 3.6 to 4.2 s |

Explorer was timed in a separate run from the other two. On one or two very
large files the drive itself is the limit, so the gain there is small.

| Other measurements | Explorer's engine | Glide |
|---|---|---|
| Permanently delete 10,000 files | 3.5 to 5 s | 0.5 s |
| Send 300 separate files to the Recycle Bin | not measured | 1.8 s |
| Thumbnails of 4K photos, per photo | 19 ms, one at a time | 2 ms, on many cores |
| Search 2.5 million names | not measured | 3 to 20 ms |

## How it works

- `engine/src/lib.rs`: one worker pool lists folders and copies, moves or deletes at the same time. Every copy goes through `CopyFile2`.
- `engine/src/index.rs`: names, sizes and dates of everything on the local drives, in memory, each drive by itself. Built by a parallel walk (about 5 s for 2.6 million items), kept on disk between starts and kept current from change notifications. No administrator rights needed.
- `engine/src/watch.rs`: hears of changes in folders, also when thousands come at once. `src-tauri/src/drives.rs`: drives that come and go, ejecting, names, BitLocker. `device.rs`: phones and cameras, and Windows' Share window. `details.rs`: extra columns, pictures of folders, libraries, what is in the cloud. `select.rs`: other programs asking to show a file.
- `src-tauri/src/shell.rs`: takes over Ctrl+V, Delete and Win+E.
- `src-tauri/src/ops.rs`: Recycle Bin, thumbnails, Windows context menu, dragging, administrator prompts.
- `src-tauri/src/thumbs.rs`: thumbnails. Photos are decoded at reduced size on many cores, kept on disk (600 MB at most), and prepared ahead for the open folder.
- `src-tauri/src/menu.rs`: reads the Windows context menu, so other programs' entries appear in Glide's own.
- `src-tauri/src/find.rs`: text inside files. `pack.rs`: looking into archives. `sync.rs`: comparing folders. `media.rs`: text in pictures, video copies, PDF pages. `erase.rs` and `heal.rs`: filling in what was removed from a photo. `lock.rs`: passwords, RAR and protected 7z. `tidy.rs`: cleaning up, disk map, tags, sorting rules.
- `src/more.ts`: the pages and dialogs for those tools. `src/trim.ts`: the trim panel in the player.
- `src/view.ts`, `src/slides.ts`: built-in viewers.
- `src/files.ts`: the file manager. `src/main.ts`: the small copier window and settings.

## Views and columns

Eight views: four sizes of icons, List, Details, Tiles and Content (Ctrl+Shift+1 to 8). Glide's List runs across and scrolls down, where File Explorer's runs down and scrolls sideways.

In Details, right-click the headings to add columns: created, dimensions, length, date taken, artist, camera and more. Drag a heading to move it, drag its edge to resize, double-click the edge to fit. The funnel in a heading shows only some items, for example one type or only today's. Search results can be sorted by their headings too; the third click brings the best matches back to the top.

"Boxes to tick" in the View menu puts a box beside each item. Large icons of folders show the photos inside. In OneDrive folders a mark says whether a file is only in the cloud, also here, or always kept here.

## Finding the way

- The small arrow beside a folder in the sidebar shows the folders inside it. Right-click an empty spot there for "Follow the folder shown" and Windows' libraries. Ctrl+Shift+E unfolds the way to the open folder.
- Pinned folders change places when dragged, and a folder dropped on the word Pinned is pinned.
- The arrow at the end of the address lists folders seen lately. Right-click Back or Forward to go several steps at once. The start page lists the folders used most.
- Phones and cameras on a USB cable appear in the sidebar once they are unlocked and set to file transfer. Files can be copied both ways, opened and deleted, but not renamed.

## Copying onto files that exist

"Compare and choose for each" shows both files side by side with size, date and picture, and takes an answer for each. If a drive has too little room, Glide says so before it starts.

## Search

Words must all match the name. Also: `*.pdf`, `ext:jpg,png`, `kind:image|video|audio|document|archive|app`,
`size:>10mb`, `date:today|week|month|year`, `folder:`, `file:`, `"exact words"`.

**Text inside files:** Ctrl+Shift+F, or the Names/Contents switch in the search box. Reads plain text, code, Word, Excel, PowerPoint, OpenDocument, EPUB, RTF and PDF (scanned PDFs have no text to find). All words must be in the file; quotes keep words together. Documents come first. A folder takes a moment, the whole PC can take minutes the first time, because the virus scanner checks every file that is opened. Folders that only programs fill (`.next`, `dist`, `site-packages`, names starting with a dot) are left out unless the search starts inside one.

## Viewers

Photos, video, music, PDF, Markdown, Word (`docx`), PowerPoint (`pptx`), Excel and CSV, code and text, archives, fonts.
They open in a window of their own, and videos wait for you to press play.
Hold Space on a file to see it and let go to close it, or press it shortly to keep it open. It works in File Explorer and on the desktop too while Glide is running. The preview pane (Alt+P) stays open beside the list. PowerPoint previews leave out charts and effects.
Old `doc` and `ppt` files only show a picture. Video uses the decoders Windows and the graphics card provide.

## Quick tools

In the right-click menu and in the Ctrl+K command box: move into new folder, resize or convert pictures, checksums,
see which program is using a file, copy names, largest files, find duplicates (compares contents).

## Bigger tools

| Tool | Where | Notes |
| --- | --- | --- |
| Compare and sync folders | Home, or Quick tools with two folders selected | Shows the differences first. Update, make the same, or both ways. Replaced and removed files go to the Recycle Bin where the drive has one. Files changed since the comparison are left alone |
| Shelf | Ctrl+B, or drag files to the bottom edge | Collects files from several folders |
| Edit a photo | E in the viewer | Crop, straighten, light and colour, drawing and text, changing the text that is in the picture, hiding, Retouch (H: brushes for healing, cloning, lightening, darkening, blur, colour and red eyes; `[` and `]` change the size), and Remove, which fills the gap from its surroundings. Saving keeps the camera data and puts the old file in the Recycle Bin |
| Earlier versions | Right-click a file, Earlier versions | Every change to files in Documents and Desktop is kept, whichever program made it: 25 MB a file at most. Click a version to open it; "What changed" compares text with the file now, "Bring back" puts it in place, × deletes it. The settings choose the folders and the room they may take (2 GB at first), show which files take the most, and delete all of it. "Files gone from here" brings back deleted ones |
| Similar photos | Right-click a folder, Quick tools | Finds the same photo in other sizes or sent by a messenger, and photos taken in a row. The best of each comes first |
| Words in photos | Just search | Photos are read in the background while the PC is plugged in. What was read stays on this PC |
| Check every copy | Settings | Reads each copy back from the drive and compares it. When moving, the original is only deleted after that |
| Interrupted copies | By themselves | After a crash or a power cut, Glide offers to go on. What already arrived is not copied again |
| Git | Bottom bar, marks in the list | Changed, new and deleted files are marked, the branch is shown below, and a click lists every change with its lines. Glide only reads, it never commits |
| Build folders of projects | Right-click a folder, Quick tools | node_modules, target, dist, .next and others with their sizes and when the project was last worked on. Listed only when the project can make them again |
| Terminal | Ctrl+` | PowerShell, Command Prompt or Git Bash below the files, in the folder shown. "Go to" brings it along |
| Servers (SSH) | Type name@server as the address, or Ctrl+K | Files of a server as a folder: copy, upload, rename, delete, open and save back. Uses the SSH of Windows with its keys and settings. Passwords are never saved |
| Folders beside Open and Save windows | Settings | When another program asks for a file, a small bar next to its window lists the folders open in Glide. A click takes the window there, keeping the name typed |
| Choosing files in Glide | Everywhere in Glide | Glide's own window for choosing files and folders |
| Edit a PDF page | PDF viewer, Edit (E), Words and objects | Delete, move (drag or arrow keys) and change the words of any line. New words use the line's own font when it has the letters, otherwise the standard font most like it |
| Edit a PDF page like a photo | PDF viewer, Edit (E), Like a photo | Everything the photo editor does, on a page: read and change text in scans and pictures (Urdu too), Heal, Clone, Remove, Hide, Draw, Crop. The wheel moves the page, Ctrl+wheel zooms. The saved page is a picture at 300 dots to the inch, and what was on it before leaves the file; other pages stay as they are and the old file goes to the Recycle Bin |
| Workspaces | Right-click a tab, or Ctrl+K | Keeps a set of tabs and split views under a name in the sidebar |
| Saved searches | The bookmark in the search field | A search that stays in the sidebar |
| What grew | Right-click a drive, or the start page | Folders that got larger since last week. Sizes are noted once a day, on this PC |
| Text from pictures | T in the viewer, or Quick tools | Uses Windows' text recognition for your language. In the viewer Urdu is read too, by Tesseract on this PC: printed Naskh well, Nastaliq with mistakes |
| Change the text in a picture | T in the viewer, then click a line | The line is typed anew in its place, in the size, colour and font most like its own. Only its letters are taken out, and what was behind them is filled in. Enter keeps it, an empty line takes the text away, Ctrl+Z brings it back. The file changes when you save |
| Trim or compress video | X in the viewer, or Quick tools | Always makes a new file |
| Merge or split PDF | Quick tools | Bookmarks and form fields are not carried over |
| Look inside archives | Double-click a ZIP, 7z, RAR or TAR | Read only |
| Disk map, temporary files, empty folders | Home, or Quick tools | Temporary files are listed once untouched for two days |
| Passwords | Open the file, or Quick tools | Opens protected ZIP, 7z, RAR and PDF, and previews protected Word, Excel and PowerPoint (2007 and newer). Makes ZIPs and PDFs with a password (AES-256), and copies without one. Passwords stay in memory; they and the readable copies go when the last window closes. Text search does not look inside protected files |
| Colour tags | Right-click, Tag | Kept by Glide, so other programs don't see them. They follow a file that is renamed or moved on the same drive |
| Sorting rules | Quick tools in a folder | Automatic sorting works while Glide is running |

## Clipboard

Ctrl+Alt+V opens what was copied before: text, links, pictures, files, code and colours, with tabs, search (also for words inside pictures) and pins. "Use Win+V instead" takes the place of the Windows one. The Paste button puts an entry into the folder open in Glide or into the program in use, and names it. It is encrypted for this Windows account and leaves out what password managers copy.

## Ask AI

Ctrl+I opens a panel that works in the open folder by itself: it lists, searches, reads (also PDF, Office and text in pictures), writes, renames, moves, copies and deletes. Every change is shown and can be undone. Chats stay on this PC, encrypted for the Windows account: the clock at the top of the panel lists them, to go on with one or delete it. After a restart, changes of an old chat can no longer be undone from the panel. Other folders, files that may hold passwords, and every command need a yes first.

DeepSeek, Claude, OpenAI, Gemini, OpenRouter, Grok, Kimi, GLM, Qwen, Mistral, Groq, Ollama, LM Studio and any other address that speaks like OpenAI. Keys are encrypted by Windows and stay on this PC. What the AI reads is sent to the chosen provider; with Ollama or LM Studio nothing leaves the PC. The code is in `src/ai.ts`, `src-tauri/src/ai.rs` (providers) and `src-tauri/src/ai_tools.rs` (tools and permissions).

## Phone and PC

Right-click, Quick tools, "Send to a phone" (or "Receive from a phone" in an empty place) shows a QR code. The phone opens it in its browser; no app and no internet, only the same Wi-Fi or a hotspot. Small files travel many at a time and large ones in pieces over four connections. The address holds a secret part and closes with the window or "Stop sharing". The first time, Windows asks whether Glide may use the network: allow it.

## Shortcuts

Explorer's own shortcuts work. Extra ones:

| Keys | Action |
|---|---|
| Ctrl+K | Run any action or jump to a folder |
| Ctrl+Y | Redo |
| Ctrl+I | Ask AI |
| Ctrl+Shift+1 to 8 | Views. Ctrl+wheel changes the icon size |
| Ctrl+arrows, Ctrl+Space | Move without selecting, add or take away the item under the frame |
| Ctrl+Shift+E | Unfold the sidebar to the open folder |
| F11 | Full screen |
| Space | Quick look: hold it, or press it shortly to keep the file open and once more to close it. In a document opened with a double click it goes on by a page |
| Ctrl+F, Home, End in a document | Find words, go to the start or the end |
| In a photo: wheel, R, S, F, E | Zoom, rotate, slideshow, full screen, edit |
| In a video: Space, [ ], comma and period, M, C, L | Play, speed, single frames, mute, subtitles, repeat |
| Ctrl+Shift+F | Search text inside files |
| Ctrl+B | Put the selection on the shelf |
| T, X in the viewer | Read or change the text in this picture, trim or compress this video (I and O set start and end) |
| Left and Right in the viewer | Next or previous file. In a document opened with a double click they turn the page of a PDF or scroll sideways, and Ctrl+Left and Right change the file. While a video plays they skip 5 seconds; Page Up and Page Down always change the file |
| Ctrl+\\ | Split view. F6 or Tab switches sides |
| Ctrl+Shift+T | Reopen a closed tab |
| Ctrl+H | Show hidden items |
| F2 with several selected | Bulk rename with a pattern |
| Ctrl+Enter | Open the folder in a new tab |

## Good to know

- Windows has no setting to replace its copy engine. In Explorer, Glide handles Ctrl+V, Delete and Shift+Delete. Explorer's own menu items and drag and drop still use Explorer.
- Open and Save windows inside other programs always belong to Windows.
- Permanent deletes can't be undone. Everything else can, with Ctrl+Z in Glide.
- Protected folders are handed to Windows, which asks for permission.
