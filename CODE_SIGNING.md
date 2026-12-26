# DebridRelay Code Signing Policy

This policy describes how official DebridRelay release binaries are built, verified, and signed.

## Build Provenance
- Official release binaries are built exclusively on GitHub-hosted runners (`windows-latest` and `ubuntu-22.04`) via [`.github/workflows/release.yml`](.github/workflows/release.yml) from public, tagged commits in [`AbdullahAlsubhi/DebridRelay`](https://github.com/AbdullahAlsubhi/DebridRelay).
- No local developer machines or self-hosted runners are used to produce official Windows release artifacts.
- Every GitHub Release publishes `SHA256SUMS.txt` alongside all installers so users and automated scripts (`install.ps1`, `install.sh`) can verify integrity.

## Scope of Signed Artifacts
When Windows code signing is enabled via SignPath.io / SignPath Foundation:
- Only official DebridRelay Windows `x64` installers (`DebridRelay_*_x64-setup.exe` and `DebridRelay_*_x64_en-US.msi`) built directly from this repository are submitted for signing.
- No third-party proprietary binaries or external executables are bundled or signed.

## Team Roles & Approval
- **Project Maintainer / Committer / Approver:** [@AbdullahAlsubhi](https://github.com/AbdullahAlsubhi)
- Release tags and signing approvals require maintainer authentication (MFA-enabled).
- Private signing keys are managed exclusively inside SignPath Foundation HSMs and are never accessible to maintainers.

## Privacy & Security
- DebridRelay collects zero telemetry, analytics, or personal data. See [PRIVACY.md](PRIVACY.md).
- To report a security issue, open a security advisory or issue at https://github.com/AbdullahAlsubhi/DebridRelay/issues.
