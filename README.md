# TabiR

TabiR is an independent native Rust terminal emulator ported from the Tabby
terminal. The Electron renderer, Angular front end and Node.js main process
are replaced with a single self-contained executable built on
`eframe`/`egui`. TabiR has its own executable and configuration directory, so
it can be installed alongside Tabby without sharing state.

## Features

- GPU-accelerated terminal rendering with `alacritty_terminal` (256 colour,
  true colour, wide characters, hyperlinks, cursor styles, scrollback,
  selection, search, bracketed paste, mouse reporting). The embedded default
  font is JetBrains Mono Nerd Font.
- Local shells through `portable-pty` (ConPTY on Windows).
- SSH through the system OpenSSH client with PTY support, saved keys,
  keepalive, jump hosts, proxies, forwarding, X11/agent forwarding and login
  scripts.
- Telnet with option negotiation and NAWS, raw TCP sockets, and serial ports
  through `serial2`.
- Profiles, nested profile groups, quick connect, built-in shell/SSH/serial
  discovery, per-profile colour schemes, environments and login scripts.
- Tabs with drag reordering, pinning, duplication, colours, progress,
  rename, restore recently closed tabs, and session recovery on restart.
- Split panes, pane navigation/resizing, maximise and explode/combine.
- Tabby-compatible YAML configuration, hotkey editor, settings UI, command
  palette, profile selector, terminal search and a native plugin ABI.
- OSC 7 cwd, OSC 8 links, OSC 9/777 notifications and progress, OSC 52
  clipboard and OSC 133 prompt marks.
- Gettext locale loading, with translated settings navigation and shell
  labels. English is the fallback.

## Downloads

Use the [latest release](https://github.com/irsyadinexus/TabiR/releases/latest):

- **Windows x64 installer**: `TabiR-x64-setup.exe` — installs under
  `C:\Program Files\TabiR`, adds Start Menu entries, optionally adds a desktop
  shortcut, and registers an uninstaller.
- **Windows x64 portable**: `TabiR-x64-windows.zip` — contains
  `TabiR-x64.exe` and the runtime assets.
- **macOS Apple Silicon DMG**: `TabiR-arm64.dmg` — open the disk image, drag
  `TabiR.app` to **Applications**, then eject the image.
- **macOS Apple Silicon app**: `TabiR-arm64.app.zip` — contains the unsigned
  `TabiR.app` bundle.

## Build

```sh
cargo build --release
```

### Windows x64

The `x86_64-pc-windows-gnu` target and a 64-bit MinGW-w64 toolchain are
required. The build script looks for `$MINGW_PREFIX`, `$HOME/mingw64` and
`PATH`:

```sh
rustup target add x86_64-pc-windows-gnu
./scripts/build-windows-x64.sh
```

The script writes `dist/TabiR-x64.exe` and stages the complete app in
`dist/TabiR-x64/`. To build the installer (requires NSIS 3 and `makensis`):

```sh
./scripts/build-windows-installer.sh
```

The installer defaults to `C:\Program Files\TabiR`, creates all-users Start
Menu entries and an optional desktop shortcut, and registers an uninstaller
in Windows Settings. It writes `dist/TabiR-x64-setup.exe`.

### macOS Apple Silicon

Build on macOS 26 or later with Xcode Command Line Tools and Rust installed:

```sh
rustup target add aarch64-apple-darwin
./scripts/build-macos-arm64.sh
```

The script builds `aarch64-apple-darwin` with a macOS 26.0 deployment
target, creates `dist/TabiR.app`, and packages it as
`dist/TabiR-arm64.app.zip` and `dist/TabiR-arm64.dmg`. The DMG contains a
drag-to-Applications link. The app bundle is unsigned;
sign and notarize it separately for distribution. On first launch, Gatekeeper
may require Control-clicking the app and choosing **Open**.

After installing the unsigned app in `/Applications`, remove its quarantine
attribute:

```sh
xattr -dr com.apple.quarantine /Applications/TabiR.app
```

Release builds use the Windows GUI subsystem, so no console window is opened.
Windows uses the wgpu/DX12 renderer with an OpenGL fallback; this avoids the
blank window that native OpenGL produces in some remote sessions and virtual
machines. Set `TABIR_RENDERER=glow` or `TABIR_RENDERER=wgpu` to force one
backend.

Startup diagnostics are appended to `%APPDATA%\tabir\tabir.log` (or the
configured config directory). The log records the chosen renderer, graphics
errors, panics with a backtrace, and the first rendered frame.

## Configuration

The configuration lives in the platform application-data directory
(`%APPDATA%\tabir` on Windows, `~/.config/tabir` on Linux,
`~/Library/Application Support/tabir` on macOS). `TABIR_CONFIG_DIR`
overrides the directory; `--config` selects an explicit file. The format is
the same YAML schema used by Tabby, but TabiR does not read or write Tabby's
own configuration directory.

The configuration directory also holds `plugins/` for native plugins. A
plugin exports `tabir_plugin_init` and registers commands via the C ABI in
`src/plugins.rs`.

## Port scope

The terminal, session, profile and desktop-integration layers are native
Rust. Electron-specific features that depend on Node.js/npm packages are
represented by native equivalents or intentionally omitted:

- native plugin ABI instead of npm/Electron plugins;
- system OpenSSH instead of the bundled SSH implementation (saved passwords
  require `sshpass` on Unix; OpenSSH prompts interactively otherwise);
- no web build;
- no tray icon, auto-updater, analytics or vault encryption;
- CSS-based theme injection, sixel graphics and ligature shaping are not
  implemented in the native renderer.

## License

MIT. See `LICENSE`.

The embedded JetBrains Mono Nerd Font is distributed under the SIL Open Font
License 1.1; see `assets/OFL.txt`.