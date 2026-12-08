# Working in this repository

## Tests run on CI, not locally

- Do not run tests locally: no `cargo test`, `scripts/release.sh test`, `bun test`, or other test suites.
- Push the branch and open or update the pull request. The `ci` workflow (`.github/workflows/ci.yml`)
  runs formatting, the web app's check and build, `bun test`, and the Rust tests.
- Read the pull request's CI results and fix what fails there.
- Write and update tests as usual. Only the running happens on CI.
- Formatters are fine to run locally (`cargo fmt --all`, `bun run format` in `web/`).
