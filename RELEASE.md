# MonkeyRoam 0.18.0

MonkeyRoam is the new name for Orbit. Existing settings, history and indexes carry over.

## What changed

- **Archives.** Open ZIP, 7z, TAR and RAR files in tabs. Preview entries and drag them out. Save changes to standard unencrypted single-part ZIPs with a backup. RAR is read-only.
- **Phones and cameras.** Browse compatible USB devices, preview media and import photos. Unlock the device and allow file transfer first. Edits to temporary copies do not sync back automatically.
- **Home.** Group favorite folders, customize menus and choose a workspace scene. Toggle ASCII progress bars in Appearance.
- **Finding files.** Search highlights matches. Use F6 to switch panes and Ctrl+Shift+Enter to open a folder in the background. Adjust indexing in Performance.
- **File details.** Sort supported media by dimensions or duration. Inspect large folders and compare logical and allocated space in Drive Properties.

## Windows builds

| Edition | x64 | ARM64 |
| --- | --- | --- |
| Installer | Orbit-setup.exe | Orbit-arm64-setup.exe |
| Portable | Orbit.exe | Orbit-arm64.exe |

Check Settings → System → About → System type. The original filenames keep signed updates compatible. The installer adds a Start menu shortcut. For portable use, save the app in a writable folder.

## Verification

Run `Get-FileHash .\Orbit.exe -Algorithm SHA256` in PowerShell, substituting your filename, and compare the result with SHA256SUMS.txt. The updater verifies detached signatures and the embedded signature. Terminal Monkey uses a private certificate. Windows may block a download. Leave Windows protections enabled.

## Testing and limits

The ARM64 build was cross-compiled. Live testing on ARM64 hardware is pending. Device features depend on Windows drivers and file transfer permissions. Media support depends on installed codecs. Back up files before testing changes to archives or transfers.
