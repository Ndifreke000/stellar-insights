# Overhaul decisions

- Platform/CI: GitHub Actions pinned to commit SHAs (tag in comment) and Docker base images pinned to digests. Kept: Dependabot/Renovate bumps both.
- Platform/CI: Node unified on 22 LTS (.nvmrc + node-version-file, engines >=22.19.0), pnpm 10.33.0 / npm 10.9 via packageManager. Kept: one toolchain across SI, SCP and SGW (.github/TOOLCHAIN.md).
- Platform/CI: least-privilege `permissions:` (write scopes moved to the jobs that use them) and `${{ github.workflow }}-PR` concurrency (cancel-in-progress only for pull_request). Kept. Job names unchanged.
- Platform/CI: Dependabot kept as the only update tool. Added docker (digests) and root npm entries; Node majors on images are held. Renovate not used.
- Platform/CI: SI CI does not install stellar-cli. deploy-mainnet.yml still uses stellar/stellar-cli:22.0.0 with a placeholder all-zero digest. Left as is because it needs the user (real digest + move to 30.x before any mainnet deploy).
- Platform/CI: Dependabot alert #96 (activesupport < 8.0.5.2, mobile/Gemfile) not fixed. cocoapods-core 1.17.0 (latest) caps activesupport < 8 and there is no patched 7.x. It is iOS build tooling only, with no Gemfile.lock. Needs a dismiss or the CocoaPods upgrade path, by the user.
