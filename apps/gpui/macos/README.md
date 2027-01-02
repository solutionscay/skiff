# Skiff (GPUI) for Apple Silicon

Run `bash apps/gpui/macos/package.sh BIN_DIR OUT_DIR VERSION MODE` on an
Apple Silicon macOS runner with Xcode. Use the version in `apps/gpui/Cargo.toml`.
Supply arm64 executables named `skiff-gpui`, `skiff`, `skiffd` and `skiff-host`.
They share `Skiff GPUI.app/Contents/MacOS` so helper lookup works from Finder.
The app displays as Skiff or Skiff Test. Both use the same bundle path.
Keep that path separate from the legacy `Skiff.app` when installing or updating.
Both modes [share the Skiff Classic daemon by default](../README.md#installed-packages).
Finder launches start the bundled `skiffd` if the default socket has no listener.

Both modes require a Developer ID Application identity and hardened runtime.
The job signs the app and its helpers. It submits the app to Apple and staples
the ticket before creating the ZIP and disk image. It then signs, notarizes
and staples the disk image. Both Gatekeeper checks must pass before upload.

- `test` uploads the DMG and ZIP as workflow artifacts. The bundle ID is
  `com.solutionscay.skiff.gpui.test`. The app has no update feed.
- `draft` uses `com.solutionscay.skiff.gpui`. It also writes `appcast.xml`
  with a Sparkle Ed25519 signature over the final ZIP.

Run either mode on upstream `main` or a matching GPUI tag on its history.
Only the packaging step receives the Apple secrets
`APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`,
`APPLE_ID`, `APPLE_PASSWORD` and `APPLE_TEAM_ID`. Missing credentials stop the job.

Drafts embed the public key from [updater.pub](../updater.pub) in `Info.plist`.
Both signing scripts require the matching step secret `SPARKLE_PRIVATE_KEY`.
Keep the key pair stable.
The scripts fetch Sparkle 2 from the upstream release and check its SHA-256
against the GitHub release asset digest. This trusts the upstream release.

Run `bash apps/gpui/macos/sign-manifest.sh FILE` on the final Linux manifest.
It writes a base64 Ed25519 signature to `FILE.sig`. Both scripts use
`sign_update` and verify the result with CryptoKit before export.

GPUI starts Sparkle on the AppKit thread. The hourly check updates the badge.
Help and the badge use a background check or a prepared update. Skiff's
confirmation sends the install choice to Sparkle. Local builds need no Sparkle SDK.
Only the release app checks the `gpui-channel/appcast.xml` feed. Each entry
points to a ZIP on its versioned GPUI release. Promote the feed only after
explicit publication.

## Mac verification pending

1. Run the test job on Apple Silicon. Check both archives, the icon and helper
   lookup in an isolated account. Check cold start and reuse of the same daemon.
2. In both modes, verify the upstream SDK layout, nested signatures,
   notarization results and tickets. Check Gatekeeper on each extracted app.
3. In draft mode, verify the ZIP and manifest signatures against the key in `updater.pub`.
   Check rejection after a byte change on disposable copies.
4. On an isolated Mac, check a manual update and a scheduled update from a
   previous signed build. Confirm relaunch and that the Tauri app bundle stays unchanged.
