# Packaging Tracks Desktop

Installers are built with the Dioxus CLI, `dx`. Its settings are in
`crates/tracks-app/Dioxus.toml`.

## Build an installer

```sh
cargo install dioxus-cli@0.7.10 --locked     # once; match the dioxus version in Cargo.lock
cd crates/tracks-app
dx bundle --desktop --release --package-types deb --out-dir dist
```

Package types: `deb`, `rpm` and `appimage` on Linux, `macos` and `dmg` on macOS, `nsis`
and `msi` on Windows. Each is built on its own system; there is no cross-building.

`.github/workflows/desktop-release.yml` does the same on all three systems when run by
hand or when a `desktop-v*` tag is pushed, and attaches the installers to the run.

| | State |
|---|---|
| `deb` | Built and inspected on Ubuntu. Not installed, which needs root. |
| `rpm`, `appimage` | Not tried. |
| macOS and Windows | Not tried. The app has never been built on either. |
| The release workflow | Never run. |

## Before a first release

- **Google sign-in for sync.** Create the OAuth client described in
  `../SYNC_PLAN.md` ("What the user has to set up") and build with
  `TRACKS_GOOGLE_CLIENT_ID` and `TRACKS_GOOGLE_CLIENT_SECRET` in the environment; they
  are compiled in. For an installed app the secret is not confidential. A build without
  them cannot sync through Google Drive. Publish the consent screen ("In production"),
  or Google expires every sign-in after 7 days.
- **Identifier.** `identifier` in `Dioxus.toml` is a placeholder. Change it to a domain
  you control. It names the app to macOS and Windows and should never change afterwards.
- **Maintainer.** The `.deb` says "Maintainer: Unknown". Add `authors` to
  `crates/tracks-app/Cargo.toml` to set it.
- **Icon.** `tools/icon.py` draws `crates/tracks-app/icons/*.png`. Windows installers
  want an `.ico` and macOS an `.icns`; add them to `icon` in `Dioxus.toml` when building
  there.

## What the Linux package sets up

- `/usr/bin/tracks-desktop`, icons, and a desktop entry made from
  `crates/tracks-app/packaging/tracks-desktop.desktop.hbs`.
- The desktop entry registers the `tracks:` link type, so `xdg-open tracks:tickler`
  starts the app or reaches the running one.
- It depends on WebKitGTK and recommends the tray library. Without the tray library the
  app runs with no tray icon.

`tracks:` links are not registered on macOS or Windows yet. macOS delivers links
through an application event the app does not listen for, and Windows needs registry
entries from the installer. Passing a link on the command line works everywhere.

## Code signing

Not set up. It needs credentials only the publisher can hold.

- **macOS:** an Apple Developer ID certificate, then notarisation. Unsigned apps are
  blocked by Gatekeeper until the user allows them in System Settings.
- **Windows:** a code-signing certificate. Unsigned installers show a SmartScreen
  warning.
- **Linux:** packages are not signed individually; a signed repository would be the
  equivalent, and is not planned.

`dx bundle` reads signing settings from `[bundle.macos]` and `[bundle.windows]` in
`Dioxus.toml`. Keep certificates in CI secrets, never in the repository.

## Updates

**Decision: no automatic updates.** The app makes no network connections at all, which
is worth keeping for a tool that holds personal data. An updater also needs signed
releases and a place to host them, neither of which exists. Users update by installing
a newer package.

Upgrading is safe for data: a newer version upgrades the database when it first opens
it, after saving a copy to `backups/` beside it. An older version refuses to open a
database made by a newer one.
