<div align="center">
<img src="icons/scurry-256.png" width="150" alt="Volt, the BugCore bug — Scurry's icon">
</div>

# Scurry

Scurry is the file manager I wanted and couldn't find, so I built it for BugCore, my Linux distro — and then figured everybody else might want it too.

It's small, it's quick to drive, and it stays out of your way:

- Three panes. You can see where you are, what's in the folder, and where your files are headed. No digging through menus.
- Built for the keyboard. Once your hands learn it, reaching for the mouse feels slow.
- Copies and moves show a real progress strip — how far along, how fast it's going, and a cancel button that actually cancels. If you've ever stared at a frozen progress bar wondering if your files died, this is the fix.
- Zip things up or unpack them right from the pane.
- One Rust + GTK4 binary. No background service sitting there eating memory while you do nothing.

On BugCore it picks up your theme and dresses to match. Anywhere else it wears its own look and gets on with it.

Free for everybody under the GPL-3. Take it, use it, tell me what's broken.

## What it does

The details, for anyone who wants them:

- **Streaming listings** — folders stay responsive while they fill in,
  even the huge ones.
- **Marks** apart from the cursor row, plus a **filter line** to narrow a
  folder down as you type.
- **Transfer totals counted first**, so the progress strip can show an
  honest overall percent and rate, not a per-file guess. Cancel is the
  button on the strip, or Esc.
- **Archive keys**: extract here (`e`) and compress to zip (`z`),
  including whole folder trees, done on a worker thread so the window
  stays live.
- **Trash with undo** — deletes, pastes, extracts and compresses are all
  one undo step.
- **Image preview** in the third pane.
- **Built-in updater** (0.4.8): Scurry quietly checks the GitHub releases
  for a newer version and offers it on a slim strip — nothing downloads
  until you say so. See [Updates](#updates).
- Hidden files stay hidden until you ask (`.`). `q` quits. The full key
  list lives on the key strip inside the app.

## Requirements

- GTK **4.12** or newer, GLib/GIO **2.72** or newer (current Arch, Fedora
  and Ubuntu are fine).
- `bsdtar` (from **libarchive**) for the archive features. Without it,
  everything else still works — the status line just says archives are
  unavailable.
- To build: a Rust toolchain (`cargo`). The first build fetches the gtk-rs
  crates from crates.io; versions are pinned by `Cargo.lock`.

## Build

```sh
cargo build --release --locked
```

The binary lands at `target/release/scurry`.

## Install (AppImage)

Download `Scurry-<version>-x86_64.AppImage` (and its `.sha256`) from the
[releases page](https://github.com/CozmicBugz/scurry/releases), then:

```sh
sha256sum -c Scurry-<version>-x86_64.AppImage.sha256
chmod +x Scurry-<version>-x86_64.AppImage
./Scurry-<version>-x86_64.AppImage
```

Put it anywhere you like — `~/bin` or `~/.local/bin` are good spots.

## Install (Flatpak)

When a ready-made `Scurry-<version>.flatpak` bundle is attached to a
release on the [releases page](https://github.com/CozmicBugz/scurry/releases):

```sh
flatpak install --user ./Scurry-<version>.flatpak
flatpak run org.bugcore.Scurry
```

The bundle needs the GNOME 47 runtime (`org.gnome.Platform`), which
Flatpak offers to install alongside if it's missing. The Flatpak builds
`bsdtar` in, so the archive features work inside the sandbox too.

The 0.4.8 release doesn't carry the bundle yet, but the manifest is in
this tree — you can build it yourself (needs `flatpak-builder` and the
GNOME 47 SDK):

```sh
flatpak-builder --user --install-deps-from=flathub build-dir org.bugcore.Scurry.yml
flatpak build-bundle ~/.local/share/flatpak/repo Scurry-<version>.flatpak org.bugcore.Scurry
```

## Install (manual, from source)

```sh
install -Dm755 target/release/scurry /usr/local/bin/scurry
install -Dm644 scurry.desktop /usr/local/share/applications/scurry.desktop
install -Dm644 icons/scurry-256.png /usr/local/share/icons/hicolor/256x256/apps/scurry.png
```

## Updates

Scurry checks the GitHub releases once, a few seconds after it starts,
and any time you pick **Check for Updates** from the right-click menu.
If a newer Scurry exists, a slim strip above the status line says so —
nothing downloads until you press the button. Set
`SCURRY_NO_UPDATE_CHECK=1` in the environment to turn the automatic
check off entirely.

How an update lands depends on how Scurry was installed:

- **AppImage** — *Update* downloads the new AppImage, verifies it
  against the sha256 published with the release, swaps it in place of
  the old file, and offers a restart. A failed or mismatched download
  changes nothing.
- **Flatpak** — the strip points at the releases page. A sandbox can't
  replace its own package, so update the Flatpak way: download the new
  bundle and `flatpak install --user` it over the old one.
- **Distro package / manual install** — the strip points at the
  releases page. Those files belong to your package manager, so Scurry
  never overwrites them; update through your usual package route.

On BugCore, Scurry ships as the distro's file manager and can also pick
up the active theme's stylesheet. Everywhere else it runs on its own
built-in look — the theme support is an optional extra that quietly does
nothing when no BugCore theme is installed.

## License

Scurry is free software under the **GNU General Public License v3.0 or
later** — see [`LICENSE`](LICENSE).

The Scurry and BugCore names and artwork are trademarks of The Bug Core
Project — see [`TRADEMARK.md`](TRADEMARK.md) for what that means for
redistribution and forks.

*Scurry is made by the BugCore project.*
