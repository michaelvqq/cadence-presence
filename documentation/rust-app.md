# Cadence Presence (Rust, macOS)

A macOS-first music-to-Discord menu-bar app.

Package: `cadence-presence`; Rust library: `cadence_presence`. The implementation
uses its own name, bundle identity, and app icon/three-capsule menu-bar mark. It
is licensed under MIT (see `LICENSE`).

## Build and run

Use macOS, Rust **1.89.0** (with rustfmt and clippy), Python 3 (`python3` on PATH),
and Apple's command-line developer tools for the native linker/SDK. This builds
for the host architecture, not a universal binary. Windows and Linux adapters
are not implemented.

From the repository root:

```sh
cargo run -- --help
cargo run -- --check-config
bash scripts/build-macos.sh
bash scripts/check-macos-bundle.sh
bash scripts/build-macos-dmg.sh
```

Help and config validation exit without creating a GUI, querying players, or
connecting to Discord. Config validation of a missing file accepts defaults and
does **not** create the file. For a safe isolated check:

```sh
cargo run -- --config "/path/to/test/config.toml" --check-config
```

The build script resolves the root relative to itself, uses the locked dependency
graph, and creates:

```text
dist/Cadence Presence.app/Contents/Info.plist
dist/Cadence Presence.app/Contents/MacOS/cadence-presence
dist/Cadence Presence.app/Contents/MacOS/cadence-media-query
dist/Cadence Presence.app/Contents/Resources/cadence-presence-icon.icns
```

It checks for `python3` before building or creating output and refuses any
existing bundle (including a symlink) without altering it. Move
an earlier bundle aside yourself before rebuilding; the script never recursively
deletes outputs. A failed copy can leave a partial new bundle to inspect/move.
Builds use `target/` even if `CARGO_TARGET_DIR` is set. The checked-in recipe is
repeatable, not a promise of bit-identical output across SDKs/toolchains.

The approved SVG/PNG/ICNS originals are preserved in `Art/Generated/`. The bundle
copies the ICNS exactly and references it with `CFBundleIconFile`; the native
template mark renders only the same three capsule shapes, without the indigo tile.
No runtime asset loading or per-status icon allocation is added.

Cargo compiles the small Objective-C helper with the local clang/SDK on macOS.
It places `cadence-media-query` beside the Rust executable in both debug and release
profiles (also with an explicit Cargo target directory/triple). Runtime resolution
uses only the executable's sibling, never the checkout, build-machine path, PATH,
or a temporary script. Keep both executables together when relocating a bundle.
A missing, non-executable, or symlinked helper fails with rebuild/reinstall guidance.
`cargo install` alone does not install the helper; use the bundle recipe.

The DMG script rebuilds the release executables and verifies an existing bundle
against the current release, plist and approved ICNS (or builds a missing bundle).
It refuses stale bundles and existing DMGs/checksum files, never overwrites them,
and stages a complete app plus an `/Applications` symlink in a unique temporary
directory. It creates compressed read-only UDZO, verifies it with `hdiutil`, then
mounts read-only/no-browse to compare metadata, both executables and icon before
detaching. A failed detach is reported and its mount path is retained for diagnosis.
No Finder, AppleScript styling, app launch, or installation runs during packaging.
The filename derives from the plist version and actual single Mach-O architecture:
on the tested Apple Silicon host, `dist/Cadence-Presence-0.1.2-macos-arm64.dmg`,
with `Cadence-Presence-0.1.2-macos-arm64.dmg.sha256` alongside it. This is not a
universal binary or evidence of x86_64 support. To check integrity:

```sh
cd dist
shasum -a 256 -c Cadence-Presence-0.1.2-macos-arm64.dmg.sha256
```

### Optional local installation (not performed by the scripts)

When ready, open the DMG yourself, drag **Cadence Presence.app** to
**Applications**, and eject the disk image. Launch the app from Applications.
It is a menu-bar accessory (`LSUIElement`), so no Dock icon or normal main window
is expected. Configure your own Discord **Application ID**, not a token, as below.
No installation, first launch or startup automation has been performed as part
of the package checks. An existing app in Applications is not replaced by a script.

**These next commands start live detection and may involve macOS consent; run
them yourself only when ready:**

```sh
cargo run --release --
# Alternatively, start the built bundle:
open "dist/Cadence Presence.app"
```

The menu bar offers status, **Share listening activity**, **Automatic**,
**Apple Music**, **Spotify**, and **Quit Cadence Presence**. A dot indicates
acknowledged active sharing. Missing Discord configuration leaves detection and
menu controls usable. Automatic selection retains a playing source, then prefers
Apple Music on a tie; an explicit preference never falls back to the other player.

While sharing a playing track, the app looks up album artwork through Apple's
public iTunes Search API and sends the resulting HTTPS CDN image URL as Discord's
external `large_image`. Lookups happen only on a new track while sharing is
enabled, are cached in memory (positive and negative results; no disk cache), and
never log titles or artists. The query therefore discloses the current track
title and artist to Apple, as ordinary catalog search traffic. The URL is passed
to `curl` on stdin, and `curl` runs with `-q` so a user `.curlrc` cannot weaken
TLS or redirect output. If no matching result is found, Discord shows the
application icon instead. There is no image proxy, account, API key, or image
hosting in this release.

This is an **unsigned, non-notarized local development bundle/DMG**, not a custom
installer or a distribution-ready app. The script performs no signing, notarization,
installation, startup registration, or security-setting changes. A host linker
may emit an ad-hoc Mach-O signature; there is no Developer ID signing step.
Gatekeeper/quarantine and Automation identity may differ between terminal and
bundle launches. No supported minimum macOS version beyond the tested build
environment is established by these checks. Gatekeeper may block this local build;
no security bypass or permission grant is provided or implied.

## Configuration and Discord setup

On macOS `config_path()` resolves exactly to:

```text
~/Library/Application Support/app.cadence-presence.desktop/config.toml
```

Here `~` denotes the user's home directory. `--config PATH` overrides this.
Missing files use defaults: sharing enabled, automatic player, no application ID.
Startup does not write a config. A successful menu preference change saves it,
creating parent directories and atomically replacing the config file. Invalid
existing files are reported, not overwritten. There is no in-app ID editor:
create/edit the file manually and quit/relaunch after changing its contents.

1. At <https://discord.com/developers/applications>, create an application with
   your own chosen identity. Copy its **Application ID** from General Information.
2. Use the numeric Application ID, **not** a bot token, client secret, or Discord
   account token. No bot or account credentials are needed.
3. Create the directory/file above and use this complete TOML example.
   **Replace the illustrative ID below with your own Application ID.**

   ```toml
   discord_application_id = "123456789012345678"
   sharing_enabled = true
   player = "automatic"
   ```

   Valid player strings are `automatic`, `apple_music`, and `spotify`.
   The ID must be 1–20 ASCII digits representing a nonzero `u64`, quoted as a
   string (leading zeros within that limit are accepted). To run
   without publishing to Discord, omit `discord_application_id` entirely.
4. Run the **Discord desktop client** and enable activity display in Discord's
   activity/privacy settings (labels can vary by client version). Browser Discord
   does not expose the local IPC socket this implementation needs. A valid-looking
   numeric ID alone does not establish a working Discord application.
5. Validate with `cargo run -- --check-config`, then start Cadence Presence
   yourself. Check the menu status for configuration, player, and IPC errors.

Preference write failures preserve the last valid persisted configuration and
appear in status. Disabling sharing takes effect for the session even when
saving fails; confirm persistence before relying on that choice after relaunch.
Configurations must be regular files of at most 65,536 bytes. Reads are limited
to that cap plus one detection byte, independent of reported file size. On macOS,
files are opened nonblocking before checking the opened handle, so a FIFO with
no writer is rejected without hanging startup or preference saves.

## Automation and privacy

The worker invokes the bundled native `cadence-media-query` subprocess.
Objective-C uses public Foundation/AppKit APIs to enumerate running Music/Spotify
processes, pins one PID, and sends read-only
Apple Event property requests to that PID. It does **not** use a bundle-addressed
`tell application`, launch a missing player, or retarget an exited process.
Queries run off the native UI thread. Each event has a one-second reply limit;
each subprocess has a three-second total watchdog, 64 KiB per-stream capture cap,
and process-group kill/reap plus scoped reader cleanup. No retained request queue,
private MediaRemote API or AppleScript execution is used.

macOS may require Automation consent for player metadata. The bundle includes
`NSAppleEventsUsageDescription` explaining this read-only access, but that key
does not grant permission. The transport sets `NSAppleEventSendNeverInteract`;
that flag controls target interaction, not Automation consent prompting. Normal
polling preserves automatic system consent semantics; an explicit diagnostic
`--no-prompt` option additionally sets `kAEDoNotPromptForUserConsent`.
Neither permission attribution (Cadence Presence, terminal/host, or helper) nor unsigned-bundle
consent behavior has been live-verified. Do not assume the bundle's identifier
is the responsible TCC identity.

If status reports a permission denial (`-1743`), inspect **System Settings →
Privacy & Security → Automation** yourself. If a relevant responsible host and
player entry exists, review/enable only the intended player access, then quit
and retry using the same launch method. If no entry/prompt exists or denial
persists, capture the metadata-free status and launch method for diagnosis;
this build does not provide a dedicated interactive permission-request flow.
No blanket TCC reset, Gatekeeper bypass, or security-setting change is part of
setup. Different launch methods or rebuilds may have different permission
behavior, so live consent remains an integration gate.

Native failures expose only a numeric AppleEvent code and one allowlisted stage
(`state`, `title`, `artist`, `album`, `duration`, `position`, `serialization`, `lookup`).
`-1743` means denied, `-1744` means consent is needed, `-1712` means an event reply
timed out, and `-600`/`-609` means the pinned process disappeared. The outer
three-second watchdog has a separate status. Unknown failures retain their numeric
code; malformed/truncated/oversized helper output fails closed. Localized NSError
text, reply descriptors and stderr are never included in status. No retries or
retargeting occur inside a query; the next ordinary poll discovers running players.

Track title, artist, album, and available playback timing are read in memory.
When sharing is enabled and eligible, these are sent over local Discord IPC as a
listening activity for Discord to display according to its settings. Configuration
stores preferences and the application ID, not listening history or credentials.
Routine status/errors do not print track metadata. Disabling sharing does not
stop local player polling. Pausing/stopping, losing the selected source, or
disabling sharing requests activity clearing; IPC errors may prevent an
acknowledged clear and are surfaced. Quit attempts a best-effort clear/disconnect;
forced termination or an unavailable Discord client cannot guarantee clearing.

## Verification record

Local automated checks (2026-11-30, macOS arm64, Rust 1.89.0):

- [x] `cargo fmt --check`
- [x] `cargo test --locked`: unit/config/selection/timing and fake media/IPC tests.
- [x] Cover lookup tests use synthetic iTunes JSON and fake sources: URL encoding,
  HTTPS-only 600px upgrade, wrong-track/insecure rejection, positive/negative
  caching and eviction, sharing-only lookup, and no publication when Disable is
  queued during a blocking lookup. One opt-in network test is excluded from CI.
- [x] Native synthetic tests use the actual production constructor and synchronous
  send API against an in-process receiver, not only a mocked transport. They cover
  PID pinning, property containers, six-property snapshots, Unicode/JSON, paused,
  stopped and unknown states, optional fields and observation anchors. All six
  GET ordinals exercise numeric reply failures and injected NSError failures for
  denied/consent/timeout/disappeared-process codes, with no retry or retargeting.
  These do not send events to installed players or request Automation.
- [x] Real dependency-free Cargo fixture builds verify debug/release helper output
  in a custom target directory, relocation, and recovery of a missing helper after
  a cached build. Native synthetic stress performs 512 pooled snapshots/3,072 GETs,
  checks equal FD/thread counts after warmup, and proves the per-iteration query,
  snapshot dictionary and JSON data deallocate after their autorelease pool drains
  (weak-reference lifetime oracle; interior descriptor/string objects are covered
  only by the external scan). RSS is reported as an observation with only a
  gross-runaway ceiling; a separate `leaks --atExit` scan reports zero leaks
  (restricted-inspection warning).
- [x] One authorized read-only `music --no-prompt` helper invocation against
  already-running Music succeeded in 242 ms, with all six snapshot fields present.
  Only state/presence/timing were reported; no track strings were printed/saved.
  This terminal/harness helper result does not verify bundled-app consent, GUI
  behavior, Spotify, or end-to-end Discord activity.
- [x] `cargo clippy --locked --all-targets -- -D warnings`
- [x] `cargo build --release --locked`
- [x] Bundle build, executable/metadata smoke checks, isolated CLI help/config.
- [x] Approved ICNS exact-copy/reference checks, headless three-capsule template
  pixels, bounded packaging failure tests, and native arm64 UDZO build with
  read-only/no-browse mount inspection, exact executable/helper/icon hashes, detach, and
  SHA-256 checksum verification. No installation or GUI launch was performed.
- [x] Per-player observation-clock regression: changing sequential query delays
  preserves track timestamps without false seek updates.
- [x] Missing Python 3 fails before Cargo or output creation; existing bundles
  are still refused without modification.
- [x] Reader-thread creation failure injection (first and second reader), plus
  unwind cleanup: the synthetic child is killed/reaped before scoped reader joins.
  Fallible thread creation and an owned child/group guard cover these paths.
- [x] Worker supervision converts Rust unwinds to one metadata-free terminal
  failure event, using the UI's existing failure-exit path; returned errors and
  orderly shutdown acknowledgments retain their existing behavior.
- [x] Oversized and exact-boundary config files, FIFO load/save without a writer,
  and overlong zero-padded IDs in both config and direct transport construction.
- [x] Headless pinned `tray-icon` dispatch: 100,000 synthetic move/enter/leave/click
  events leave zero events in the default receiver. Startup installs a discarding
  handler before any native icon exists; unused mouse events are not forwarded.
- [x] Opt-in sustained tests: 100,000 worker/controller transitions with bounded
  fakes, 300 isolated IPC success/error lifecycles, and 384 synthetic subprocess
  cleanup runs. Each process must return to its exact initial FD/thread counts
  for three consecutive samples before the 250 ms observation/acceptance cutoff;
  first/peak/final counts are logged.
  macOS can briefly expose exiting reader threads after `pthread_join` returns,
  so a single immediate count is not a reliable resource-plateau assertion.
- [x] Virtual-clock resource-observer regressions cover delayed native teardown,
  a rebounding count, persistent thread/FD growth, sampler deadline overrun and
  oversleep, and sampler panic propagation before or during a matching streak.
  Persistent growth still fails; the observer does not raise the allowed counts.
  Best-effort diagnostic enumeration cannot replace the primary failure summary
  on a Rust panic. The cutoff is not a hard runtime guarantee: synchronous native
  queries, failure diagnostics and OS descheduling cannot be preempted in-process.
- [x] Six focused `leaks --atExit` processes (tray dispatch, worker load, IPC load,
  subprocess load, supervision, config) reported zero leaks. Every scan warned
  that macOS restricted inspection of the non-debuggable process.

Repeat the additional headless checks explicitly:

```sh
python3 scripts/test-tray-dispatch.py
python3 scripts/test-macos-package.py
python3 scripts/test-native-build.py
cargo test --locked --test reliability -- --ignored --nocapture --test-threads=1
cargo test --locked --test presence sustained_ipc -- --ignored --nocapture --test-threads=1
cargo test --locked --lib sustained_subprocess -- --ignored --nocapture --test-threads=1
CADENCE_TRAY_LEAKS=1 python3 scripts/test-tray-dispatch.py
```

The tray dispatcher is crate-private, so that script compiles the exact pinned
source in a temporary test crate with an appended internal test and the app's
shared startup helper. It does not alter registry sources, fork the product
dependency, create a tray icon, or run an AppKit event loop. Python 3.11+ is
required for this optional test harness. Runtime dependency versions are checked
against the app's lockfile.

Resource counts and `leaks --atExit` checks are scoped observations, not proof
that the app is leak-free or crash-free. Reachable queues can escape leak reports;
the tray test therefore asserts receiver length directly. Allocator high-water
caching is not treated as leaked ownership or tested with exact RSS assertions.
Worker panic status excludes the panic payload; Rust's standard panic hook can
still write diagnostics to stderr. Supervision does not catch native exceptions,
OOM/abort or SIGKILL, or promise an acknowledged activity clear after a panic.
Subprocess cleanup covers the child and its original process group; descendants
that escape that group and retain pipes can still delay reader joins. Stalled
filesystems remain outside the config read's size/type protections. Native
termination is not equivalent to the explicit Quit acknowledgment protocol, and
human menu-command bursts still use the existing unbounded command channel.

**App-context live manual checks below were NOT performed.** The single helper
check above and automated/fake successes are
not evidence of native menu usability, real permission grants, or live Discord
interoperability. Before relying on this app, perform and record:

- [ ] Apple Music metadata and activity with a real track.
- [ ] Spotify metadata and activity with a real track.
- [ ] Unicode metadata end-to-end in Discord.
- [ ] Pause and stop clearing.
- [ ] Seek timestamp refresh.
- [ ] Both players playing (automatic source retention/tie break).
- [ ] Switching explicit player preference.
- [ ] Disabled sharing clears visible Discord activity.
- [ ] Discord restart/reconnect publishes the latest state.
- [ ] Denied Automation is surfaced and recovery works for the launch method.
- [ ] Relaunch restores saved sharing/player preferences.
- [ ] Quit clears activity and removes the native tray item.

CI repeats formatting, tests, Clippy, release build, bundle/icon smoke checks,
bounded fake-tool packaging failures, actual DMG build/read-only mount inspection, and
isolated CLI checks on macOS with Rust 1.89.0. It does not run live integrations.
This section is the durable verification summary. Transient execution reports
remain local, untracked working records rather than public documentation.

## Deferred

Animated covers, an image proxy or self-hosted artwork cache, updates, startup
registration, advanced customization, additional players, Windows integration,
Linux MPRIS, custom installers, signing, and notarization remain outside this
release.
