<div align="center">
  <img src="images/orbit.png" width="100" alt="">
  <h1>Orbit Windows File Manager</h1>
  <p>Browse two folders side by side, search across drives and preview files in place.</p>
  <p><strong>Free for Windows 10 &amp; 11 · x64 and ARM64 · Built in Rust</strong></p>
  <p><a href="https://sapeepik.github.io/Orbit-Windows/">Visit the website</a> · <a href="#keyboard-shortcuts">Keyboard shortcuts</a> · <a href="privacy.txt">Privacy</a> · <a href="https://github.com/SapeEpik/Orbit-Windows/issues">Report an issue</a></p>
</div>

![Orbit Home showing favorites, cloud locations and drive usage](images/preview.png)

## Get Orbit

The first Microsoft Store release is in certification. We’ll add the download link here when it’s available. Orbit is free and supports Windows 10 version 2004 or later and Windows 11 on x64 and ARM64.

This repository hosts the website, documentation and issue tracker for Orbit by Terminal Monkey.

## A quick tour

- **Work in two folders.** Split the window, compare folders, link pane navigation and save your tabs as a workspace.
- **Find files across drives.** Choose local folders, drives or network shares to index. Filter results by path or type. Check folder sizes and find large files in Drive Properties.
- **Preview before opening.** Inspect images, text and PDFs, or play supported audio and video. Press **F3** for Quick Look and use the arrow keys to browse neighboring files.
- **Organize a project.** Gather items on the Shelf, rename files in batches, create archives and restore items from the Recycle Bin.
- **Connect storage.** Browse synced cloud folders, Windows shares, SFTP, WebDAV and FTP. Use encrypted connections when available.
- **Make it yours.** Change the accent, font, scale, background and list density in Settings.

| Indexed search | Preview and file details |
| --- | --- |
| ![Search by name, location and type](images/indexed.png) | ![Text preview and file properties](images/info.png) |
| **Grid view** | **Command palette** |
| ![Music folder in grid view](images/folder-views.png) | ![Command palette showing actions and shortcuts](images/commands.png) |

## Keyboard shortcuts

### Move around

| Shortcut | Action |
| --- | --- |
| <kbd>Ctrl+T</kbd> | New tab |
| <kbd>Ctrl+W</kbd> | Close tab |
| <kbd>Ctrl+L</kbd> | Edit the folder path |
| <kbd>Alt+Up</kbd> | Go to the parent folder |
| <kbd>Ctrl+D</kbd> | Toggle split view |

### Find and preview

| Shortcut | Action |
| --- | --- |
| <kbd>Ctrl+P</kbd> | Search indexed locations |
| <kbd>Ctrl+F</kbd> | Filter the current folder |
| <kbd>Ctrl+K</kbd> | Open the command palette |
| <kbd>Space</kbd> | Toggle the preview pane |
| <kbd>F3</kbd> | Open or close Quick Look |

### Organize

| Shortcut | Action |
| --- | --- |
| <kbd>Ctrl+Shift+N</kbd> | Create a folder |
| <kbd>Ctrl+Shift+R</kbd> | Rename a batch of files |
| <kbd>Ctrl+Shift+A</kbd> | Add to Shelf |
| <kbd>Ctrl+Shift+S</kbd> | Open Shelf |
| <kbd>Ctrl+Shift+W</kbd> | Open saved workspaces |

## Privacy and indexing

Orbit keeps its search index on your PC. It stores names, paths, sizes and folder totals. The tray icon lets you pause or stop indexing after the main window closes. Stopping the indexer keeps the saved index. See the [privacy policy](privacy.txt) for controls, storage locations and cleanup instructions.

## Support

[Report a bug or suggest a feature](https://github.com/SapeEpik/Orbit-Windows/issues/new). Include your Windows version, Orbit version and steps to reproduce the problem. Issues are public. Remove private paths, filenames, account details and credentials before posting.

For privacy questions, security concerns or private support, email [orbit@terminalmonkey.sh](mailto:orbit@terminalmonkey.sh).
