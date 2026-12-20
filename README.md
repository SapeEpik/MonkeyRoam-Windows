<div align="center">
  <img src="images/orbit.png" width="100" alt="">
  <h1>Orbit Windows File Manager</h1>
  <p>Browse two folders side by side, search across drives and preview files in place.</p>
  <p><strong>Free for Windows 10 &amp; 11 · x64 and ARM64 · Built in Rust</strong> · <a href="LICENSE">MPL-2.0</a></p>
  <p><a href="https://sapeepik.github.io/Orbit-Windows/">Visit the website</a> · <a href="#build-from-source">Build from source</a> · <a href="#keyboard-shortcuts">Keyboard shortcuts</a> · <a href="privacy.txt">Privacy</a> · <a href="https://github.com/SapeEpik/Orbit-Windows/issues">Report an issue</a></p>
</div>

## Download Orbit 0.12.4

| Windows | x64 · Intel and AMD | ARM64 · Windows on Arm |
| --- | --- | --- |
| **Installer** | [Orbit-setup.exe](https://github.com/SapeEpik/Orbit-Windows/releases/download/v0.12.4/Orbit-setup.exe) | [Orbit-arm64-setup.exe](https://github.com/SapeEpik/Orbit-Windows/releases/download/v0.12.4/Orbit-arm64-setup.exe) |
| **Portable** | [Orbit.exe](https://github.com/SapeEpik/Orbit-Windows/releases/download/v0.12.4/Orbit.exe) | [Orbit-arm64.exe](https://github.com/SapeEpik/Orbit-Windows/releases/download/v0.12.4/Orbit-arm64.exe) |

Choose **Installer** for a Start menu shortcut or **Portable** to run Orbit directly. Both editions save preferences locally. If you’re unsure, check **Settings → System → About → System type** in Windows.

These builds are signed with Terminal Monkey’s private code-signing certificate. Windows may show a SmartScreen warning. Installing the certificate is optional and affects all users of the PC. You can decline it and still use Orbit and its signed updates.

[SHA-256 checksums](https://github.com/SapeEpik/Orbit-Windows/releases/download/v0.12.4/SHA256SUMS.txt) · [Privacy](https://github.com/SapeEpik/Orbit-Windows/blob/main/privacy.txt) · [Report a problem](https://github.com/SapeEpik/Orbit-Windows/issues/new)

[Release notes and verification instructions](https://github.com/SapeEpik/Orbit-Windows/releases/tag/v0.12.4) · Windows 10 version 2004 or later and Windows 11

![Orbit Home showing favorites, cloud locations and drive usage](images/preview.png)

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

## Build from source

The [Rust source](src/main.rs) is for Orbit 0.12.6 in development. Its About and updates page opens the [license](https://sapeepik.github.io/Orbit-Windows/licensing.html#license) and [branding policy](https://sapeepik.github.io/Orbit-Windows/licensing.html#branding) directly. This public edition uses the public GitHub release feed without requesting GitHub credentials. It verifies signed updates with the included public keys. The original signed downloads above are unchanged.

On Windows, install stable Rust with the MSVC toolchain, Visual Studio Build Tools with **Desktop development with C++**, and the Windows SDK. Run these commands in a Developer PowerShell window.

```powershell
git clone https://github.com/SapeEpik/Orbit-Windows.git
cd Orbit-Windows
cargo test --release --locked --bin Orbit
cargo build --release --locked --bin Orbit
.\target\release\Orbit.exe
```

For ARM64 cross-compilation, install the ARM64 MSVC tools and a compatible C compiler for native dependencies. Add the target with `rustup target add aarch64-pc-windows-msvc` and pass `--target aarch64-pc-windows-msvc` to the build command.

Explore the [Cargo manifest](Cargo.toml), [application modules](src/), [updater](src/updater.rs) and [signature verification](src/signing.rs). Local builds are unsigned. This snapshot excludes publisher signing tools, private keys and Microsoft Store submission files.

## License and branding

Orbit’s source code is licensed under the [Mozilla Public License 2.0 (MPL-2.0)](LICENSE). You can use, modify and distribute the code, including commercially. If you distribute a build, tell recipients where to get the corresponding MPL-covered source, including your changes to covered files. Keep the required notices intact.

The [branding policy](TRADEMARK.md) covers the Orbit name, planet logo and Terminal Monkey identity. You can share unchanged official releases with their branding intact. Give distributed forks a distinct name and icon. Third-party components retain their own licenses.

## Support

[Report a bug or suggest a feature](https://github.com/SapeEpik/Orbit-Windows/issues/new). Include your Windows version, Orbit version and steps to reproduce the problem. Issues are public. Remove private paths, filenames, account details and credentials before posting.

For privacy questions, security concerns or private support, email [orbit@terminalmonkey.sh](mailto:orbit@terminalmonkey.sh).
