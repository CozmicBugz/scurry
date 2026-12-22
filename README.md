# Scurry

Scurry is a small, keyboard-first file manager for Linux, written in Rust
with GTK4.

Three panes — parent, current, preview — in the manner of ranger and Yazi:
the cursor row is the selection, files open with the system default, and
almost everything is a keystroke away.

## What it does

- **Three panes** (parent · current · preview) with streaming directory
  listings — folders stay responsive while they fill in.
- **Marks** apart from the cursor row, plus a **filter line** to narrow a
  folder down as you type.
- **Copy / move with a real progress meter**: totals counted first, then a
  slim strip shows overall progress, percent, live rate, and the current
  file — with Cancel (button or Esc) when a transfer runs long.
- **Archives**: extract here (`e`) and compress to zip (`z`), including
  whole folder trees, done on a worker thread so the window stays live.
- **Trash with undo** — deletes, pastes, extracts and compresses are all
  one undo step.
- **Image preview** in the third pane.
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

## Install (manual)

```sh
install -Dm755 target/release/scurry /usr/local/bin/scurry
install -Dm644 scurry.desktop /usr/local/share/applications/scurry.desktop
install -Dm644 icons/scurry.svg /usr/local/share/icons/hicolor/scalable/apps/scurry.svg
install -Dm644 icons/scurry-256.png /usr/local/share/icons/hicolor/256x256/apps/scurry.png
```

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
