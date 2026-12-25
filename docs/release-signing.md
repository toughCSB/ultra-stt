# Release Signing Setup

> **Ultra STT personal fork:** The following document describes the inherited upstream signing pipeline, not this repository's release destination. Personal previews are published only to the user-owned private [`toughCSB/ultra-stt`](https://github.com/toughCSB/ultra-stt) repository. See [the personal release notes](releases/v1.1.62-personal.1.md). Do not configure or publish to the upstream repositories below for an Ultra STT personal release. The current preview uses manual downloads, not the inherited signed updater workflow.

OpenTypeless releases are built in `toverwu-qaq/opentypeless` and published to
`tover0314-w/opentypeless`.

The legacy Release Drafter workflow is disabled in both repositories. If a
same-tag draft was created before this change landed, release preflight refuses
to mutate it automatically; inspect and remove the stale draft before retrying.

## Required GitHub Secrets

Set these secrets on `toverwu-qaq/opentypeless`, because that repository runs
the GitHub Actions workflow.

macOS:

- `APPLE_CERTIFICATE`
- `APPLE_CERTIFICATE_PASSWORD`
- `APPLE_SIGNING_IDENTITY`
- `APPLE_ID`
- `APPLE_PASSWORD`
- `APPLE_TEAM_ID`
- `APPLE_EXPECTED_SIGNER_SHA256`: lowercase SHA-256 digest of the leaf Developer ID Application certificate

Tauri updater:

- `TAURI_SIGNING_PRIVATE_KEY`
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`

Cross-repository publishing:

- `RELEASE_TOKEN`

Windows PFX fallback:

- `WINDOWS_CERTIFICATE`: base64-encoded PFX code signing certificate
- `WINDOWS_CERTIFICATE_PASSWORD`: required when `WINDOWS_CERTIFICATE` is set
- `WINDOWS_TIMESTAMP_URL`: optional timestamp server URL; defaults to DigiCert

These PFX secrets are retained only for historical reference. The current
production release workflow has no PFX path.

Windows installers are published only through the dedicated `Release Windows`
workflow. The `Release macOS` workflow has no Windows path.
`signing_mode: signpath` requires the production signer and remains the
recommended default. `signing_mode: unsigned` is an explicit release-operator
exception: the workflow requires both installers to be completely unsigned and
still enforces Tauri updater signatures, checksums, pinned source provenance,
and the final asset gate. Test-signed or invalidly signed installers are never
accepted as unsigned. Unsigned installers may show Windows SmartScreen or
Unknown Publisher warnings.

Windows SignPath:

- `SIGNPATH_API_TOKEN`: token for a SignPath user that is a submitter for the
  selected signing policy
- `SIGNPATH_ORGANIZATION_ID`: SignPath organization ID
- `SIGNPATH_PROJECT_SLUG`: SignPath project slug
- `SIGNPATH_SIGNING_POLICY_SLUG`: SignPath signing policy slug
- `WINDOWS_EXPECTED_SIGNER_THUMBPRINT`: thumbprint of the trusted production Authenticode leaf certificate

The SignPath project and GitHub trusted build system must point to
`toverwu-qaq/opentypeless`, because that repository runs the GitHub Actions
workflow and owns the GitHub artifact submitted to SignPath. Signed Windows
artifacts are still published to `tover0314-w/opentypeless`.

The Windows SignPath workflow uses the project's default artifact
configuration. This default artifact configuration must have a `<zip-file>`
root because GitHub's `actions/upload-artifact` action stores files as a ZIP
archive.

Signing policies whose slug starts with `test-` or `test_` are dry-run only.
They may verify the build-to-SignPath integration, but the workflow refuses to
publish those installers to a production GitHub Release. Publishing requires a
production SignPath policy, an Authenticode result of `Valid`, and an exact
match with `WINDOWS_EXPECTED_SIGNER_THUMBPRINT`.

For a complete release, dispatch `Release macOS`, then dispatch `Release Windows` with the approved
`signing_mode` and `publish_release` set to `true`. Run `Staple macOS Release Assets` if Apple
notarization completes asynchronously. Finally, run `Finalize Release`; it
promotes the prerelease only after all platform signatures, the exact asset
inventory, signed build-provenance manifests, and the immutable asset digest
snapshot pass. Each provenance manifest binds its platform assets to the exact
official Tag SHA and CI/CD SHA used for the build.
`Finalize Release.windows_signing_mode` must match the mode used by the Windows
build. The Windows job verifies the installer signatures and checksums on a
native runner; the complete immutable asset snapshot is checked by the other
platform jobs and once more immediately before promotion.

Freeze the official repository's `main` branch from the moment the official tag
is created until `Finalize Release` completes. Every stage pins and rechecks the
official Tag SHA and the CI/CD build SHA. `Finalize Release` normally runs from
that exact CI/CD SHA; a later CI/CD commit is accepted only when the build SHA is
its ancestor and every intervening change is limited to release automation or
release documentation. Any application, dependency, or packaging-input change
after the build intentionally stops the release.

## Windows Certificate Notes

Use a real code signing certificate. SSL/TLS certificates do not sign Windows
desktop apps. EV certificates get Microsoft SmartScreen reputation immediately;
OV certificates can still show SmartScreen warnings until reputation builds.

If you receive a `.pfx`, encode it before saving it as a GitHub secret:

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("certificate.pfx")) |
  Set-Content -NoNewline windows-certificate-base64.txt
```

Save the content of `windows-certificate-base64.txt` as `WINDOWS_CERTIFICATE`.
