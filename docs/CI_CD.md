# Ferrum Paint CI/CD

## Release policy

An intentional push of a stable version tag (`vMAJOR.MINOR.PATCH`) runs the **Release** workflow. After every required gate passes, it automatically publishes that version as the latest stable GitHub release. There is no routine manual draft-publication step.

**Run workflow** on the Release Actions page is always a **non-publishing dry run**, including when a tag is selected. It performs the builds and package checks but never creates a release or changes latest. Use `main` to test workflow changes without inventing a new app version.

## What gates publication

1. **Preflight:** release-helper regression tests and checksum-pinned actionlint; stable numeric version; exact tag/Cargo.toml/Cargo.lock agreement; nonempty versioned release notes. Tagged source must be reachable from `main`.
2. **Windows:** locked release-mode Rust tests, locked installer build, executable/installer version metadata, and isolated real Inno Setup updater tests. The updater fixtures cover ordinary/canonical DOS paths, UNC path conversion, unsafe device-path rejection, installation-directory preservation, retained settings and wrong-version rejection. They do not modify a user's installed copy.
3. **Ubuntu:** locked release-mode Rust tests and a `.deb` built with pinned cargo-deb 3.8.0. The **exact build artifact**, not a separately rebuilt package, is checksum/provenance-verified before installation in clean Ubuntu 26.04 and 24.04 containers. Both check package and installed versions, installed files, linked and runtime-loaded libraries, a PNG → PDN → Ferrum → PNG round trip, desktop-entry validity and a real app window under Xvfb/software OpenGL.
4. **macOS:** locked release-mode Rust tests and a universal DMG build. The exact DMG is verified and mounted read-only; bundle versions, both arm64/x86_64 slices, the ad-hoc signature and the native-host conversion round trip must pass.
5. **Assembly:** installers must match each build job's pre-upload manifest, source SHA, version, filename, size, SHA256 and package header. A flat verified bundle and `SHA256SUMS` are generated.
6. **Publication:** the publisher independently rechecks the bundle and remote tag, stages a draft, verifies GitHub's uploaded asset sizes/digests/official URLs, downloads and hashes all four public-facing assets, checks the tag/latest again, then publishes stable/latest and confirms its metadata and asset identities.

The four published assets are the Windows Setup.exe, Ubuntu amd64 .deb, universal macOS .dmg and `SHA256SUMS`. The internal provenance manifest remains a workflow artifact. Additional checksum files do not interfere with the in-app updater's exact installer-name matching.

## Preparing the next real release

- Finish and test the changes. Update `Cargo.toml` and the matching root package entry in `Cargo.lock` using Cargo. Do not remove or regenerate the dependency lockfile unnecessarily.
- Write `docs/releases/vX.Y.Z.md` for that exact stable version, then commit and push the release source to `main`.
- Push the intentional matching tag. Replace `X.Y.Z` below with the real prepared version:

  ```sh
  git tag -a vX.Y.Z -m "Ferrum Paint vX.Y.Z"
  git push origin vX.Y.Z
  ```

- Watch the [Release workflow](https://github.com/tlorne96/FerrumPaintDotNet/actions/workflows/release.yml). Successful checks automatically produce the stable release. No local publication script is required.

Never move/reuse an existing release tag or overwrite released installers. The app version alone does not trigger publication: the matching tag push is required.

## Testing pipeline changes without publishing

Push the workflow changes to `main`, then open **Actions → Release → Run workflow → main**. Main pushes also run **Pipeline checks** and **Ubuntu .deb test**. The latter calls the same exact-artifact Ubuntu installation workflow used for releases.

The dry run must finish with successful build/install/assembly jobs and a **skipped publish job**. Its verified bundle is available as `validated-release` for 30 days. It must leave the existing stable release unchanged.

Local helper regression tests require Python 3.11 or later and no third-party Python packages:

```sh
python -m unittest discover -s packaging/ci -p 'test_*.py' -v
python packaging/ci/release.py preflight
```

On Linux, `bash packaging/ci/check-workflows.sh` downloads the official pinned actionlint archive, verifies its SHA256 before execution, and checks every workflow (with ShellCheck when available). CI runs this in preflight as well as the separate pipeline-check workflow, so a separate main check is not relied on to gate a tag release.

## Failures and recovery

A build, test or assembly failure prevents the publisher from running. A failure while uploading or download-verifying leaves the staged draft unpublished; the existing latest stable release is not advanced. Nothing automatically deletes or replaces release assets.

For a transient publication failure, re-run the **failed publisher job** while the original validated artifact is retained. It may resume a partial draft only when every existing asset matches the original tested bytes. Rebuilding all jobs can produce different installer bytes (for example build timestamps); a conflicting existing draft is intentionally rejected rather than silently overwritten. Inspect the draft and failure before taking any manual recovery action.

An already published release is only accepted idempotently when its assets and notes match; it is never edited to replace assets or notes. An older tag cannot displace a newer latest stable version. Per-ref workflow concurrency prevents in-progress cancellation; a separate publication lock serializes stable/latest updates across tags. GitHub concurrency is not a FIFO release queue, so watch any pending tag runs.

## Permissions and genuine limits

Build/test workflows use `contents: read`, and checkout does not persist credentials. Only the tag-push publisher has `contents: write`; its short-lived `GITHUB_TOKEN` is supplied only to the publication step. No account token is embedded in source, artifacts or installers. This change does not alter branch protection; review repository/workflow changes carefully. Checksums verify artifact continuity, not whether committed source is trustworthy.

Windows fixture tests do not cover every real user's install permissions or live unsaved-document upgrade. Ubuntu container checks do not exercise an interactive pkexec upgrade, a full GNOME/Wayland desktop or every distribution. macOS checks run the universal binary on the runner's native architecture, not both hardware types; ad-hoc signing is not Apple Developer ID signing/notarization. Those limits remain documented rather than being presented as fully tested OS upgrades.

The initial automation rollout is verified using a non-publishing main-branch run. No extra app release is made for testing; live GitHub-token draft upload/publication is first exercised by the next intentional new-version tag. Publication logic and fail-closed recovery are tested locally/CI with a mocked GitHub API.

## Implementation and sources

- `.github/workflows/release.yml`: gated tag publication and dispatch dry run.
- `.github/workflows/ubuntu-install-test.yml`: reusable exact-artifact installation gates.
- `.github/workflows/deb-test.yml`: main-branch Ubuntu package validation.
- `.github/workflows/pipeline-checks.yml`: read-only helper tests and workflow lint.
- `packaging/ci/release.py`, `test_release.py`, `check-workflows.sh`: source/artifact/API gates and regressions.

GitHub documentation: [reusable workflows](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows), [workflow artifacts and digest validation](https://docs.github.com/en/actions/tutorials/store-and-share-data), [release API](https://docs.github.com/en/rest/releases/releases), and [release asset API](https://docs.github.com/rest/releases/assets). Packaging/tool documentation: [cargo-deb](https://github.com/kornelski/cargo-deb) and [actionlint installation](https://github.com/rhysd/actionlint/blob/main/docs/install.md).
