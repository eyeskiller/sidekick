<div align="center">

<img src="assets/logo.svg" width="112" alt="SideKick logo">

# SideKick

### Kick and Twitch in one desktop app

Streams, chat, clips and recordings from both, side by side.<br>
Free and open source, for Windows, Linux, and macOS.

<a href="#windows"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/readme/windows-dark.svg"><img src="assets/readme/windows-light.svg" alt="Download for Windows" height="46"></picture></a>&nbsp;
<a href="#linux"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/readme/linux-dark.svg"><img src="assets/readme/linux-light.svg" alt="Download for Linux" height="46"></picture></a>&nbsp;
<a href="https://discord.gg/S2BajkcC72"><img src="assets/readme/discord.svg" alt="Join the Discord" height="46"></a>

[![Latest stable version](https://img.shields.io/github/v/release/SideSystems/sidekick?style=flat-square&label=stable&color=0a9f4f&labelColor=161a18)](https://github.com/SideSystems/sidekick/releases/latest)
[![Latest nightly version](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fgithub.com%2FSideSystems%2Fsidekick%2Freleases%2Fdownload%2Fnightly%2Flatest.json&query=%24.version&label=nightly&style=flat-square&color=7d2ef0&labelColor=161a18)](https://github.com/SideSystems/sidekick/releases/tag/nightly)
[![CI status](https://img.shields.io/github/actions/workflow/status/SideSystems/sidekick/ci.yml?branch=main&style=flat-square&label=CI&labelColor=161a18)](https://github.com/SideSystems/sidekick/actions/workflows/ci.yml)
[![License: GPL-3.0](https://img.shields.io/github/license/SideSystems/sidekick?style=flat-square&color=2563eb&labelColor=161a18)](LICENSE)

[Website](https://sidekick.side-systems.eu/en) · [Features](#features) · [Install](#install) · [Nightly](#stable-or-nightly) · [Contributing](#contributing)

<img src="assets/readme/channel.webp" alt="A live channel in SideKick: the player, channel details and chat side by side" width="100%">

</div>

## A look inside

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/readme/multi.webp" alt="Two Kick and two Twitch streams in a grid with tabbed chat">
      <p><b>Multistream</b><br>Up to four streams at once, Kick and Twitch together, with every chat in its own tab.</p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/readme/twitch.webp" alt="A Twitch channel in SideKick with its live chat">
      <p><b>Twitch channels</b><br>The same player, chat, videos and clips as on Kick, 7TV emotes included.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/readme/browse.webp" alt="Browsing Twitch categories while a Kick stream plays in the mini player">
      <p><b>Browse and mini player</b><br>Look through Kick or Twitch categories while your stream keeps playing in the corner.</p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/readme/reels.webp" alt="A clip in Reels with buttons to save it or open the channel">
      <p><b>Reels</b><br>Kick clips one after another: from your follows, one category or the whole of Kick.</p>
    </td>
  </tr>
</table>

## Features

- **Player:** its own low-latency player up to 1080p60, with rewind into the running broadcast, a mini player and an audio-only mode.
- **Chat:** 7TV, BTTV and FFZ emotes, mentions, highlighted words, polls, predictions and moderation tools.
- **SideChat:** your chat in a small separate window that can stay on top of a game or OBS.
- **Follows:** synced with your Kick account, with go-live notifications, a tray icon and taskbar shortcuts.
- **Clips and recordings:** watch, create and download clips. Recordings remember where you stopped.
- **Big Picture:** a keyboard-driven mode for the couch or a TV (<kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>B</kbd>).
- **Themes** that change the whole app, not only the accent colour.
- **English and Czech.**

## Install

### Windows

Windows 10 or 11. No administrator rights needed.

1. Download `SideKick_<version>_Setup.exe` from the [latest release](https://github.com/SideSystems/sidekick/releases/latest).
2. Run it and press **Install**.

> [!NOTE]
> Windows may show a blue _"Windows protected your PC"_ screen, because the installer does not have a code signing certificate yet.
> Choose **More info**, then **Run anyway**.

### Linux

An x86_64 AppImage for distributions with glibc 2.39 or newer: Ubuntu 24.04+, Debian 13, Fedora 40+, Arch and others.

1. Download `SideKick_<version>_amd64.AppImage` from the [latest release](https://github.com/SideSystems/sidekick/releases/latest).
2. Make it executable and start it:

   ```sh
   chmod +x SideKick_*_amd64.AppImage
   ./SideKick_*_amd64.AppImage
   ```

> [!NOTE]
> Signing in needs a Secret Service: GNOME Keyring, KWallet or KeePassXC.

SideKick updates itself on both systems (**Settings → Updates**). Every update is checked against the signing key built into the app
before it runs.

## Stable or Nightly

SideKick Nightly is a separate app. It installs next to the stable one and has its own settings and sign-in, so you can keep both.

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/logo.svg" width="56" alt="">
      <p><b>SideKick</b><br>The version for everyday use. New features arrive here once they are ready.</p>
      <p><a href="https://github.com/SideSystems/sidekick/releases/latest"><img src="https://img.shields.io/github/v/release/SideSystems/sidekick?style=flat-square&label=version&color=0a9f4f&labelColor=161a18" alt="Latest stable version"></a></p>
      <p><a href="#install"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/readme/stable-dark.svg"><img src="assets/readme/stable-light.svg" alt="Get SideKick" height="46"></picture></a></p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/logo-nightly.svg" width="56" alt="">
      <p><b>SideKick Nightly</b><br>Built every night from the latest changes. May have bugs.</p>
      <p><a href="https://github.com/SideSystems/sidekick/releases/tag/nightly"><img src="https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fgithub.com%2FSideSystems%2Fsidekick%2Freleases%2Fdownload%2Fnightly%2Flatest.json&query=%24.version&label=version&style=flat-square&color=7d2ef0&labelColor=161a18" alt="Latest nightly version"></a></p>
      <p><a href="https://github.com/SideSystems/sidekick/releases/tag/nightly"><img src="assets/readme/nightly.svg" alt="Get SideKick Nightly" height="46"></a></p>
    </td>
  </tr>
</table>

## How it works

The interface is a React app in a system WebView. The Rust side does what a page cannot or should not: it keeps the tokens, talks to Kick
and installs updates.

```mermaid
flowchart TB
  ui["<b>Interface</b><br>React, TypeScript"]
  core["<b>Core</b><br>Rust, Tauri 2"]

  ui --> video["Live video"]
  ui --> twitch["Twitch<br>API and chat"]
  ui --> emotes["7TV, BTTV, FFZ<br>emotes"]
  ui <-->|"Tauri IPC"| core
  core <-->|"tokens"| keys[("System<br>credential store")]
  core --> kick["Kick<br>API and chat"]
  core -->|"token requests"| server["<b>server/</b><br>token proxy, Partners,<br>usage count"]
  core -->|"signed updates"| releases["GitHub Releases"]
  server -->|"adds the client secret"| login["Kick sign-in"]

  classDef green stroke:#0a9f4f,stroke-width:2px
  classDef purple stroke:#7d2ef0,stroke-width:2px
  class ui,core green
  class server,releases purple
```

Green is the app, purple is what the project runs or publishes. The diagram shows the main paths. On Linux the Rust side also plays the live video, through mpv. More diagrams:
[how sign-in works](docs/building.md#how-the-client-secret-stays-out-of-the-app) and
[how a release is made](docs/releasing.md).

## Privacy

- Watching and reading chat work without signing in.
- Sign-in tokens are kept in the system credential store, never in plain files.
- Kick token requests go through a small [token proxy](server/README.md) that adds the app's client secret. It logs nothing.
- The same server handles SideKick Partners and badges.
- An anonymous usage count sends a random id and the app version every few hours. No account, name or IP address is stored, and you
  can turn it off in **Settings → Updates**.
- Everything else goes straight from your computer to Kick, Twitch and the services you turn on.

## Contributing

Bug reports, fixes and translations are all welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md), or ask on
[Discord](https://discord.gg/S2BajkcC72).

SideKick is built with [Tauri 2](https://tauri.app), Rust, React and TypeScript. To run it from source you need Node 24, pnpm 10+
and stable Rust:

```sh
git clone https://github.com/SideSystems/sidekick.git
cd sidekick
pnpm install
pnpm tauri dev
```

| Guide                                    | What is in it                                                |
| ---------------------------------------- | ------------------------------------------------------------ |
| [Building from source](docs/building.md) | System packages, your own Kick developer app, running checks |
| [Releasing](docs/releasing.md)           | How stable and nightly builds are made, signed and published |
| [Token proxy](server/README.md)          | The server that keeps the Kick client secret out of the app  |
| [Security](SECURITY.md)                  | How to report a security problem privately                   |

<details>
<summary><b>Project layout</b></summary>

| Path                   | What lives there                                                                                                        |
| ---------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| `src/`                 | The React frontend: `features/` (screens and their state), `kick/` and `platforms/` (Kick and Twitch adapters), `i18n/` |
| `src/kick/unofficial/` | Integrations with undocumented Kick endpoints                                                                           |
| `src-tauri/`           | The Rust side: sign-in, secrets, HTTP to Kick and Twitch, the native Linux player, updates                              |
| `installer/`           | The Windows installer and uninstaller (a small Tauri app)                                                               |
| `server/`              | The token proxy and the SideKick Partners and badges API (Vercel functions)                                             |
| `scripts/`             | Release build, signing and the Linux AppImage build                                                                     |
| `release-notes/`       | Notes for each version, shown in the app after an update                                                                |

</details>

## License

Copyright © 2026 Side Systems and contributors.

SideKick is free software under the [GNU General Public License v3.0 or later](LICENSE). Third-party artwork used by the themes and
chat effects is not covered by that license; see [ASSETS.md](ASSETS.md). Third-party code is listed in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

SideKick is an independent project. It is not affiliated with, endorsed by or sponsored by Kick, Twitch or Spotify. It uses
undocumented APIs that can change or break at any time.
