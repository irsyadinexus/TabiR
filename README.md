# TabiR

TabiR is an independent native Rust terminal emulator. It is a port of the
Tabby terminal. TabiR replaces the Electron renderer, Angular front end and
Node.js main process with one self-contained executable built on
`eframe`/`egui`. TabiR has its own executable and configuration directory. Thus
it can be installed next to Tabby without shared state.

## Features

- GPU-accelerated terminal rendering with `alacritty_terminal`. Supports 256
  colour, true colour, wide characters, hyperlinks, cursor styles, scrollback,
  selection, search, bracketed paste and mouse reporting. The embedded default
  font is JetBrains Mono Nerd Font.
- Local shells through `portable-pty`, with ConPTY on Windows. WSL sessions
  start in their saved Linux directory.
- SSH through the system OpenSSH client with PTY support, saved keys,
  keepalive, jump hosts, proxies, forwarding, X11/agent forwarding and login
  scripts.
- Telnet with option negotiation and NAWS, raw TCP sockets, and serial ports
  through `serial2`.
- Profiles, nested profile groups, quick connect, built-in shell/SSH/serial
  discovery, per-profile colour schemes, environments and login scripts.
- Tabs with drag reordering, pinning, duplication, colours, progress, rename,
  recent-tab restore and session recovery on restart. A restored inactive tab
  does not show an activity marker until you visit it.
- Split panes, pane navigation and resizing, maximise and explode/combine.
- TabiR supports Tabby-compatible YAML configuration, a hotkey editor, a
  settings UI, a command palette, a profile selector, terminal search and a
  native plugin ABI.
- OSC 7 cwd, OSC 8 links, OSC 9/777 notifications and progress, OSC 52
  clipboard and OSC 133 prompt marks.
- Gettext locale loading supports translated settings navigation and shell
  labels. English is the fallback.

## Downloads

TabiR 0.1.5 is the current release. Version 0.1.5 adds Linux x64 packages for
Ubuntu 24.04. Use the
[latest release](https://github.com/irsyadinexus/TabiR/releases/latest):

- **Windows x64 installer**: `TabiR-x64-setup.exe` installs under
  `C:\Program Files\TabiR`, adds Start Menu entries, optionally adds a desktop
  shortcut, and registers an uninstaller.
- **Windows x64 portable**: `TabiR-x64-windows.zip` contains
  `TabiR-x64.exe` and the runtime assets.
- **macOS Apple Silicon DMG**: `TabiR-arm64.dmg`. Open the disk image, drag
  `TabiR.app` to **Applications**, then eject the image.
- **macOS Apple Silicon app**: `TabiR-arm64.app.zip` contains the unsigned
  `TabiR.app` bundle.
- **Linux x64 Ubuntu package**: `TabiR-x64-linux.deb` installs `/usr/bin/tabir`,
  a desktop launcher, an icon and documentation.
- **Linux x64 portable**: `TabiR-x64-linux.tar.gz` contains `tabir`, a desktop
  launcher, an icon, the README and the LICENSE.

On Ubuntu, install the downloaded package:

```sh
sudo apt install ./TabiR-x64-linux.deb
```

For the portable archive, extract it and start `./TabiR-x64-linux/tabir`.

## Build

```sh
cargo build --release
```

### Windows x64

You need the `x86_64-pc-windows-gnu` target and a 64-bit MinGW-w64 toolchain.
The build script looks for `$MINGW_PREFIX`, `$HOME/mingw64` and `PATH`:

```sh
rustup target add x86_64-pc-windows-gnu
./scripts/build-windows-x64.sh
```

The script writes `dist/TabiR-x64.exe` and stages the complete app in
`dist/TabiR-x64/`. To build the installer (requires NSIS 3 and `makensis`):

```sh
./scripts/build-windows-installer.sh
```

The installer uses `C:\Program Files\TabiR` by default. It creates all-users
Start Menu entries and an optional desktop shortcut. It registers an
uninstaller in Windows Settings and writes `dist/TabiR-x64-setup.exe`.

Windows release builds use the Windows GUI subsystem. No console window opens.
Windows uses the wgpu/DX12 renderer with an OpenGL fallback. This avoids the
blank window that native OpenGL produces in some remote sessions and virtual
machines.

### macOS Apple Silicon

Build on macOS 26 or later. Install Xcode Command Line Tools and Rust:

```sh
rustup target add aarch64-apple-darwin
./scripts/build-macos-arm64.sh
```

The script builds `aarch64-apple-darwin` with a macOS 26.0 deployment target.
It creates `dist/TabiR.app` and packages it as `dist/TabiR-arm64.app.zip` and
`dist/TabiR-arm64.dmg`. The DMG contains a drag-to-Applications link. The app
bundle does not have a signature. Sign and notarize it separately before
distribution. On first start, Gatekeeper may require a Control-click on the app
and the **Open** command.

After you install the unsigned app in `/Applications`, remove its quarantine
attribute:

```sh
xattr -dr com.apple.quarantine /Applications/TabiR.app
```

If macOS still reports that TabiR is damaged, apply an ad-hoc signature and
remove the quarantine attribute:

```sh
codesign --force --deep --sign - /Applications/TabiR.app
xattr -dr com.apple.quarantine /Applications/TabiR.app
```

The signing command requires Xcode Command Line Tools.

### Linux x64 (Ubuntu)

Build on Ubuntu x86_64 with Rust, `dpkg-deb` and `objdump` installed:

```sh
./scripts/build-linux-x64.sh
```

The script builds the native Linux binary and writes:

- `dist/TabiR-x64-linux.tar.gz` contains the portable `TabiR-x64-linux/`
  directory with `tabir`, `tabir.desktop`, `icon.png`, `README.md` and
  `LICENSE`.
- `dist/TabiR-x64-linux.deb` installs `/usr/bin/tabir`, a desktop entry in
  `/usr/share/applications/tabir.desktop`, an icon in
  `/usr/share/icons/hicolor/1024x1024/apps/tabir.png` and documentation under
  `/usr/share/doc/tabir/`.

The binary embeds the fonts, colour schemes, locales and configuration
defaults. The Debian package declares the X11, Wayland, OpenGL/EGL and Vulkan
runtime libraries that the desktop renderer can load. Official release
packages build on Ubuntu 24.04 and require glibc 2.39 or later.

Linux and macOS use the OpenGL renderer by default and fall back to wgpu. Set
`TABIR_RENDERER=glow` or `TABIR_RENDERER=wgpu` to force one backend. On Linux,
native notifications use `notify-send` when it is installed.

TabiR writes startup diagnostics to `tabir.log` in the configuration directory:
`%APPDATA%\tabir\tabir.log` on Windows, `~/.config/tabir/tabir.log` on Linux
and `~/Library/Application Support/tabir/tabir.log` on macOS. The log records
the selected renderer, graphics errors, panics with a backtrace, and the first
rendered frame.

## Configuration

TabiR stores configuration in the platform application-data directory. The
directory is `%APPDATA%\tabir` on Windows, `~/.config/tabir` on Linux and
`~/Library/Application Support/tabir` on macOS. `TABIR_CONFIG_DIR` overrides
the directory. The `--config` option selects an explicit file. The format is
the same YAML schema that Tabby uses. TabiR does not read or write Tabby's own
configuration directory.

The configuration directory also holds `plugins/` for native plugins. A plugin
exports `tabir_plugin_init` and registers commands through the C ABI in
`src/plugins.rs`.

## Port scope

The terminal, session, profile and desktop integration layers are native Rust.
TabiR replaces Electron features that depend on Node.js/npm packages with
native equivalents or omits them:

- native plugin ABI instead of npm/Electron plugins.
- system OpenSSH instead of the bundled SSH implementation. Saved passwords
  need `sshpass` on Unix. OpenSSH prompts interactively otherwise.
- no web build.
- no tray icon, auto-updater, analytics or vault encryption.
- the native renderer does not implement CSS theme injection, sixel graphics
  or ligature shaping.

## License

MIT. See `LICENSE`.

The embedded JetBrains Mono Nerd Font uses the SIL Open Font License 1.1. See
`assets/OFL.txt`.
