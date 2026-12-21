# Building from source

Requirements: Node 24, pnpm 10+, Rust stable. On Windows the MSVC toolchain; WebView2 is already part of Windows 11. On Linux
`webkit2gtk-4.1`, `libayatana-appindicator` (GTK3), `librsvg`, `openssl` and GStreamer with the good, bad and libav plugins. On macOS
Xcode Command Line Tools (and a normal macOS SDK/WebKit runtime, included with macOS).

```sh
git clone https://github.com/SideSystems/sidekick.git
cd sidekick
pnpm install
pnpm tauri dev
```

The first Rust build takes a few minutes. After that the frontend reloads on save and Rust changes restart the app.

## Your own Kick developer app

A build from source has no Kick app built in, so on first launch SideKick asks you to connect one of your own:

1. Open <https://kick.com/settings/developer> (2FA must be on) and create an app.
2. Set its redirect URL to `http://localhost:51735/callback`.
3. Enable the scopes `user:read`, `channel:read`, `chat:write` and `moderation:ban`.
4. Paste the client ID and secret into SideKick. They are checked with Kick and kept in the system credential store.

To build your app into the executable instead, copy `src-tauri/env.local.example` to `src-tauri/.env.local` and fill it in:

| Variable             | What it is                                                                                                |
| -------------------- | --------------------------------------------------------------------------------------------------------- |
| `KICK_CLIENT_ID`     | Client ID of the Kick developer app. Public; it ends up in the executable.                                |
| `KICK_AUTH_PROXY`    | URL of your token proxy (see [server/](../server/README.md)), which holds the client secret.              |
| `KICK_CLIENT_SECRET` | Only for local builds without a proxy. It is readable inside the executable, so never share such a build. |
| `TWITCH_CLIENT_ID`   | A public Twitch app for Twitch sign-in (device code flow, no secret).                                     |

Environment variables win over `.env.local`. Changing them needs a rebuild.

## Checks

```sh
pnpm format:check                                # prettier
pnpm typecheck
pnpm test                                        # frontend (vitest)
cargo test --manifest-path src-tauri/Cargo.toml  # Rust
cd server && npm test                            # token proxy
```

## How the client secret stays out of the app

Kick requires the client secret for token requests even with PKCE, and anything inside an executable can be read out of it. Release
builds therefore contain only the client ID. Token requests (sign-in, refresh, app token) go to the token proxy in [server/](../server/README.md),
which adds the secret and forwards them to Kick. The release script builds with an empty secret and refuses to continue if the secret
turns up in the binary.

```mermaid
sequenceDiagram
  autonumber
  actor You
  participant App as SideKick
  participant Proxy as Token proxy
  participant Kick

  You->>App: Sign in
  App->>Kick: Open the approval page (client ID, PKCE challenge)
  You->>Kick: Log in and approve
  Kick-->>App: Code, sent to localhost:51735
  App->>Proxy: Code and PKCE verifier
  Proxy->>Kick: The same request with the client secret
  Kick-->>Proxy: Access and refresh token
  Proxy-->>App: Access and refresh token
  Note over App: The refresh token goes to the system credential store,<br/>the access token stays in memory
```
