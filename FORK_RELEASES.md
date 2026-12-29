# Fork releases

Carry reads `.carry/config.json` on `carry/control`. It replays the configured patch branches onto `anomalyco/opencode` `dev`, verifies the stack, then promotes it to `gkze/patches`. Update the patch branches rather than editing the promoted stack. Keep `.github/workflows/fork-release.yml`, `script/fork/manifest.mjs`, and `script/fork/publish.mjs` identical on `carry/control` and the release patch: nightlies run the control branch's copies, and the `version` job fails if they differ.

The nightly workflow builds Rune Web before compiling the CLI, then bundles that same CLI in each Mac app. The GitHub prerelease includes the upstream and patch commits in `RECONCILIATION.json`, plus `SHA256SUMS`. The `@gkze/opencode` package uses GitHub Packages with the `nightly` dist-tag for nightlies and the `fork` dist-tag for manual `fork-v*` tags.

## Switching from Electron

Quit Electron and install the matching Rune ZIP manually. The Mac app is ad-hoc signed and not notarized. Rune uses a separate profile and looks for settings in the fork's Electron profile. It only offers newer fork releases with Rune ZIP size sidecars. Review the update and restart to install it. Update the standalone CLI separately with Bun.

## Fork CI

When no macOS runner picks up a desktop job, `fork-reacquire.yml` on `carry/control` reruns only that job, up to ten attempts. A build that runs and fails is never rerun. Nightlies run lint and typecheck one workspace at a time to bound memory on hosted runners. A manual dispatch of **Fork release** builds artifacts without publishing. Dispatching **Carry** can promote and publish a nightly, even for an already promoted candidate.
