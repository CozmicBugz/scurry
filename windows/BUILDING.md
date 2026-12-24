# Building Scurry for Windows

Scurry is a single-file Rust/GTK4 app. The Windows build is a
cross-compile from Linux against the MSYS2 UCRT64 GTK4 stack; the same
recipe works on a Windows MSYS2 host with the paths adjusted.

## Pieces

- Target: `x86_64-pc-windows-gnu` (rustup).
- GTK stack: MSYS2 **UCRT64** repo packages (gtk4, glib2, adwaita +
  hicolor icon themes, librsvg for the SVG pixbuf loader), extracted
  to a prefix. The `.pc` files' `prefix=` must point at the real
  extracted prefix.
- Linker: `rust-lld` with the MSYS2 CRT objects/libs:
  - `crt2.o` from the MSYS2 CRT package (rustc's bundled self-contained
    crt2.o references symbols mingw-w64 v14 removed).
  - `-L <prefix>/lib` and `-L <prefix>/lib/gcc/x86_64-w64-mingw32/<v>`.
  - `windows-sys`'s build script needs `x86_64-w64-mingw32-dlltool`
    on PATH (any mingw binutils provides it).
  - mingw-w64 v14 quirk: `libmingw32.a`'s `crtdll_atexit_register`
    member and `crt2.o` both define a strong `atexit`. Strip the
    symbol from that one member (`objcopy -N atexit`) and rebuild the
    archive index; the member's other symbol
    (`__mingw_dll_atexit_table_func_ptr`) is still needed.
- `.cargo/config.toml` (local, not committed — paths are
  machine-specific) carries the `[target.x86_64-pc-windows-gnu]`
  linker + rustflags above, plus one link-arg for the resource object.
- `PKG_CONFIG_PATH=<prefix>/lib/pkgconfig`, `PKG_CONFIG_ALLOW_CROSS=1`.

## Icon + version resource

```
x86_64-w64-mingw32-windres --define _WIN32 --define _WIN64 \
  --define __x86_64__ -F pe-x86-64 -I <prefix>/include \
  windows/scurry.rc -O coff -o windows/scurry-res.o
```
`scurry.rc` embeds `scurry.ico` and a VERSIONINFO whose version must
match `Cargo.toml`. Link `scurry-res.o` via the config's link-arg.
The crate sets `windows_subsystem = "windows"` on Windows builds, so
no console window appears.

## Packaging (both ship, same version)

Stage one app folder: `scurry.exe` + the DLL closure walked from the
exe's imports (61 DLLs for 0.4.10) + `gspawn-win64-helper*.exe` +
`lib/gdk-pixbuf-2.0/2.10.0/loaders/*.dll` and a generated
`loaders.cache` + `share/glib-2.0/schemas` (with `gschemas.compiled`)
+ `share/icons/{Adwaita,AdwaitaLegacy,hicolor}` + `LICENSE.txt`.

- **Portable:** zip the staged folder —
  `Scurry-<version>-Windows-Portable.zip`.
- **Installer:** NSIS 3 (`makensis`), script `windows/installer.nsi`:
  `makensis -DSTAGE=<staged folder> -DVERSION=<version> installer.nsi`
  → `Scurry-<version>-Setup.exe`. Per-user install to
  `%LOCALAPPDATA%\Programs\Scurry`, Start menu shortcut, uninstaller
  registered under HKCU Add/Remove Programs. No admin required.

## Known Windows behaviour differences (honest list)

- Tree copies on Windows use the portable fallback engine
  (cfg(not(unix)) copy_file_native): chunked read/write instead
  of copy_file_range, permissions via set_permissions, and the
  copied file's modified time is NOT preserved (std has no
  portable mtime setter). Symlink entries are recreated with
  symlink_file/symlink_dir, which Windows may refuse without
  the privilege or Developer Mode; a refusal counts as that
  entry's copy failure.
- Undo-restore from Trash (Ctrl+Z after a delete) reads the
  freedesktop trash layout; Windows deletes go to the Recycle Bin via
  GIO, so restore finds nothing to restore. Delete itself works.
- The built-in updater is notify-only outside the Linux AppImage, by
  design.
- The BugCore theme stylesheet is not present on Windows; Scurry
  falls back to its built-in stylesheet, by design.
- Archive extraction needs `bsdtar` (bundled with Windows 10 1803+ as
  `tar.exe` in System32; Scurry calls `bsdtar` by name, so extraction
  depends on a bsdtar being on PATH under that name).
- Runtime behaviour is verified by cross-compile + static checks in
  the build environment; first real-hardware Windows run is still
  owed — see the GitHub release notes.
