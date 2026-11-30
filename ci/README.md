# Continuous integration

`github-actions-ci.yml` is the GitHub Actions workflow for this repo. It is
kept here (not under `.github/workflows/`) only because the credential used to
push this branch lacks the GitHub `workflow` OAuth scope, which is required to
create or update files under `.github/workflows/`.

**To activate it**, someone with `workflow` scope (or via the GitHub web UI)
should move it into place:

```sh
mkdir -p .github/workflows
git mv ci/github-actions-ci.yml .github/workflows/ci.yml
git commit -m "Activate CI workflow"
git push
```

The workflow runs: `cargo fmt --check`, `cargo clippy`, `cargo test`,
`cargo build --release`, and the black-box acceptance suite
(`test_meta` + `test_robustness`) against a freshly built `xpilot-meta` image.
The game-server compatibility phase and the classic reference-oracle run need
external images and are run with `scripts/acceptance.sh` outside CI.
