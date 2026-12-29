# Skiff GPUI for Apple Silicon

Run `bash apps/gpui/macos/package.sh BIN_DIR OUT_DIR VERSION MODE` on an
Apple Silicon macOS runner with Xcode. Use the version in `apps/gpui/Cargo.toml`.
Supply arm64 executables named `skiff-gpui`, `skiff`, `skiffd` and `skiff-host`.
They share `Skiff GPUI.app/Contents/MacOS` so helper lookup works from Finder.

Both modes write `skiff-gpui-X.Y.Z-macos-aarch64.dmg` and the matching ZIP.
The scripts never publish assets.

- `test` uses ad hoc signatures, the bundle ID `com.solutionscay.skiff.gpui.test`
  and no feed. Keep these artifacts in CI.
- `draft` uses `com.solutionscay.skiff.gpui`. It requires Developer ID signing,
  hardened runtime, Apple notarization and stapling. The ZIP contains the
  stapled app. The DMG also has its own ticket. The script writes
  `appcast.xml` with a Sparkle Ed25519 signature over the final ZIP.

Use an isolated trusted release runner for drafts. Supply the Tauri settings
`APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`,
`APPLE_ID`, `APPLE_PASSWORD` and `APPLE_TEAM_ID` through the signing step.
Use the repository variable `SPARKLE_PUBLIC_KEY` and step secret
`SPARKLE_PRIVATE_KEY` for both signing scripts. Keep the key pair stable.
The scripts fetch Sparkle 2 from the upstream release and check its SHA-256
against the GitHub release asset digest. This trusts the upstream release.

Run `bash apps/gpui/macos/sign-manifest.sh FILE` on the final Linux manifest.
It writes a base64 Ed25519 signature to `FILE.sig`. Both scripts use
`sign_update` and verify the result with CryptoKit before export.

GPUI starts Sparkle on the AppKit thread. The shared menu calls
`crate::macos_update::check_for_updates()`. Local builds need no Sparkle SDK.
Only the release app checks the `gpui-channel/appcast.xml` feed. Each entry
points to a ZIP on its versioned GPUI release. Promote the feed only after
explicit publication.

## Mac verification pending

1. Run the test job on Apple Silicon. Check both archives, the icon and helper
   lookup in an isolated account with a private daemon.
2. In a trusted draft job, verify the upstream SDK layout, nested signatures,
   notarization results and tickets. Check Gatekeeper on each extracted app.
3. Verify the ZIP and manifest signatures against the configured public key.
   Check rejection after a byte change on disposable copies.
4. On an isolated Mac, check a manual update and a scheduled update from a
   previous signed build. Confirm relaunch and that Tauri remains separate.
