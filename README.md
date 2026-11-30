# Cadence Presence

A small macOS menu-bar app that shares what you are listening to on Discord.

It reads the current track from **Apple Music** or **Spotify** and publishes a
Discord **Listening** activity with the track title, artist, album, playback
progress, and album artwork.

This is a source-only project. Build it yourself; no binaries are distributed.

## Features

- Apple Music and Spotify detection, automatic or pinned per player.
- Track, artist, album, progress bar, and album cover in your Discord profile.
- Menu-bar controls: status, share on/off, player choice, quit.
- Clearing the activity on pause, stop, disable, or quit.
- Read-only, process-pinned player queries: the app never launches a player.
- No telemetry, accounts, tokens, or bundled credentials. Your Discord
  Application ID is the only identifier you configure.

## Requirements

- macOS. Developed and tested on macOS 15 (Apple Silicon, arm64); other versions
  and Intel builds are unverified.
- Rust 1.89 with `rustfmt` and `clippy`.
- Apple's command-line developer tools (`clang` and the macOS SDK).
- Python 3 for the packaging checks.
- The Discord desktop app, signed in, with activity sharing enabled.

## Build and run from source

```sh
git clone https://github.com/michaelvqq/cadence-presence.git
cd cadence-presence
cargo test --locked
cargo run --release
```

The app is a menu-bar accessory (`LSUIElement`), so it has no Dock icon or main
window. Look for the three-bar icon in the menu bar.

To build a local `.app` bundle and disk image instead:

```sh
bash scripts/build-macos.sh
open "dist/Cadence Presence.app"
```

The build scripts never sign, notarize, install, or launch the app. Detailed
build, packaging, and verification notes are in
[`documentation/rust-app.md`](documentation/rust-app.md).

## Configure your own Discord Application ID

Everyone must use their own Discord Application ID. There is no shared app ID,
bot, or token in this repository.

1. Open <https://discord.com/developers/applications> and create an application.
   Its name is what friends see in your activity.
2. Copy the numeric **Application ID** from General Information. Do not use a bot
   token or client secret.
3. Create or edit the configuration file:

   `~/Library/Application Support/app.cadence-presence.desktop/config.toml`

   ```toml
   discord_application_id = "YOUR_APPLICATION_ID"
   sharing_enabled = true
   player = "automatic"   # or "apple_music" / "spotify"
   ```

   Missing fields use defaults: sharing enabled, automatic player, no ID.
   Startup does not create the file; a successful menu change saves it.
4. Quit and reopen Cadence Presence after editing the file.
5. In Discord, enable **User Settings → Activity Privacy → Share your detected
   activities**.

If no Application ID is configured, the menu bar reports
“Discord configuration required; detection only” and nothing is shared.

macOS asks for permission the first time the app reads a player. Denying it
leaves detection unavailable until you allow the app under
**System Settings → Privacy & Security → Automation**.

## How it works

- A worker polls the running player every two seconds through a small native
  helper that sends read-only `core/getd` Apple Events to the player's process ID.
- The selected track becomes a Discord activity over the local Discord IPC
  socket, using the Listening activity type. No Discord API token is used.
- While sharing a playing track, the app queries Apple's public iTunes Search API
  for a cover image and passes the resulting HTTPS CDN URL to Discord as an
  external image. Results are cached in memory; nothing is written to disk.

## Privacy

- Playback metadata is read locally and sent only to your local Discord client.
- The current track title and artist are sent to Apple's public catalog API to
  look up cover art, only while sharing is enabled. This is ordinary search
  traffic; no account or API key is involved.
- No analytics, telemetry, or remote logging.
- Configuration stays in your home directory.

## Limitations

- Source-only: there are no downloadable binaries. Build and run it yourself.
- Not signed or notarized. macOS Gatekeeper may warn about a locally built app.
- macOS only. Windows and Linux are not implemented.
- Album art requires an exact catalog match; otherwise Discord shows the
  application icon.
- Apple Music and Spotify only.

## License

MIT. See [`LICENSE`](LICENSE).

Cadence Presence is an independent implementation. It is not affiliated with
Discord, Apple, Spotify, or Music Presence.
