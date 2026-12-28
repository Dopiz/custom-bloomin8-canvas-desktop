# Bloomin8 Desktop

[![Give me a Boba!](https://img.shields.io/badge/Give%20me%20a-Boba%21-CCA78C?style=for-the-badge&logo=buymeacoffee&logoColor=white)](https://dopiz.bobaboba.me)

> **Unofficial — personal research project.** This is a hobby project I built
> to study my own device. It is **not an official BLOOMIN8 / ARPOBOT product
> and has no connection to them whatsoever**: not affiliated with, endorsed by,
> sponsored by, or supported by them. See the [Disclaimer](#disclaimer).

A desktop app (macOS, plus experimental Windows 10/11) that controls a
**Bloomin8 colour e-ink Canvas** directly over your LAN — **no cloud, no
account, no sign-in**. Push photos and widgets, manage the device's gallery and
playlists, and schedule recurring refreshes, all from a native app that lives
in your tray.

Built with **Tauri v2 (Rust) + React 19 + TypeScript + Tailwind v4**, and
crafted with Claude Code.

<p align="center">
  <img src="docs/demo/bloom8-desktop-demo-dark.gif" alt="Bloomin8 Desktop demo" width="800">
</p>

## Features

- **Multiple devices** — add Canvases by LAN IP and switch between them from the
  sidebar. Every device keeps its own settings, gallery, and schedules; the
  active device's real name and Wi-Fi/IP are shown in the header.
- **Local library → framed push** — keep your own image originals on your
  machine, then push any of them with per-push display settings (orientation,
  fit / fill / auto, black or white border). Images are processed **client-side**
  to the exact panel size, with a live picture-frame preview.
- **On-device view** — browse the images actually stored on the Canvas.
- **Widgets** — crypto prices, weather (with one-tap "use my location"), and a
  countdown. Preview, then push, in portrait or landscape.
- **Per-device schedules** — cron-based recurring pushes of a widget *or* a
  fixed image from your library; enable/disable each schedule and review run
  history.
- **Device control** — rename, sleep timers, BLE wake, reboot, clear screen,
  and launch-at-login.
- **Battery-friendly** — the Canvas is a sleepy, battery-powered device and
  any request keeps it awake, so the app never polls it. It shows the
  last-known status ("Asleep · last seen …"), only fetches live info when you
  press Refresh, and wakes the device only for a push or the Wake button.
- **Light / dark theme.**

> **Scheduling is local.** The Canvas firmware has no scheduling API — the
> official phone app does it via its cloud. This app schedules entirely on your
> machine, so recurring pushes only fire while it is running (it stays in the
> tray after you close the window).

> **Playlists are disabled in this first release.** The device-native playlist
> flow (build a rotation from images already on the device) still needs work, so
> its UI is turned off for now — the code is kept behind a flag
> (`PLAYLISTS_ENABLED` in `src/components/OnDeviceDialog.tsx`) and will return in
> a later version.

## Install

Download the installer for your platform from the
[Releases](https://github.com/Dopiz/custom-bloomin8-canvas-desktop/releases)
page.

- **macOS** — universal `.dmg` (Apple Silicon + Intel).
- **Windows 10/11 (x64)** — `.exe` or `.msi`. **Experimental:** the Windows
  build compiles and bundles in CI but has had little hands-on testing; widget
  rendering and BLE wake in particular may not work yet. The installers are
  unsigned, so SmartScreen warns on first launch (*More info → Run anyway*).

## Open API reference

This app talks to the Canvas over its **LAN HTTP protocol** — the same
real-time, action-oriented endpoints the device exposes for `show` / `upload`
/ settings / gallery / playlist operations. There is **no scheduling endpoint
on the device**; all recurring pushes are driven locally by this app (see the
scheduling note above).

The device protocol is documented in BLOOMIN8's official Home Assistant
integration:

- Official OpenAPI spec: <https://github.com/ARPOBOT-BLOOMIN8/eink_canvas_home_assistant_component/blob/main/openapi.yaml>
- Home Assistant component repo: <https://github.com/ARPOBOT-BLOOMIN8/eink_canvas_home_assistant_component>

## Development

```sh
pnpm install
pnpm tauri dev          # run the app in dev mode
pnpm build              # frontend typecheck + build (tsc && vite build)
cargo test --manifest-path src-tauri/Cargo.toml   # Rust unit tests (MockDevice, no hardware)
```

CI builds and unit-tests macOS and Windows on every pull request
(`.github/workflows/build.yml`). Releases are cut from **Actions → Release →
Run workflow** (`.github/workflows/release.yml`), which bumps the version,
tags it, and publishes the installers.

## Disclaimer

This is an **unofficial, personal research and hobby project**, made purely for
my own study of a device I own. It has **nothing to do with the official
BLOOMIN8 product or its makers**: it is **not affiliated with, endorsed by,
sponsored by, or supported by** ARPOBOT or BLOOMIN8, and it is not an official
app.

"Bloomin8", "BLOOMIN8" and any related names, logos, or trademarks belong to
their respective owners and are used here **only to identify the device this
tool is compatible with**. The app icon is this project's own artwork, not an
official mark. Please don't contact BLOOMIN8 support about this app — they
don't make it and can't help with it.

It is shared for personal, educational, non-commercial use. The software is
provided **"AS IS", without warranty of any kind**, express or implied. **Use
it at your own risk** — the author accepts no responsibility for any impact on
your device, data, or network.

It communicates directly with the Canvas over your local network using a
**device protocol that is not guaranteed to be stable or publicly supported**;
a firmware update may change or break it at any time.
