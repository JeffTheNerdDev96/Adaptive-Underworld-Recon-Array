# Contributing to A.U.R.A. (Standard Edition)

Thank you for contributing to Adaptive Underworld Recon Array (A.U.R.A.).

This repository is the Standard Edition: a Rust application with no AI or LLM features. The Python edition with the AI copilot is a separate project: [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool). Do not send Python edition changes to this repository.

---

## Scope Rules

All contributions must follow these rules:

- No ESI calls.
- No AI, LLM, or local model integrations, API calls, or dependencies inside the application itself (using AI/LLM coding tools to help write or review contributions is fine).
- No telemetry or analytics.
- No network connections except the XMPP and Mumble clients the user starts. See [DEVELOPER.md](DEVELOPER.md). Opening a TeamSpeak join link is an OS handoff and does not create a network connection in A.U.R.A.
- No credentials written to disk.

Changes that break a rule will not be merged.

---

## Ways to Help

### 1. Testing

Test on Windows, Linux, and macOS. Report:

- Build failures, with the command and the full error output.
- Layout problems, with the tab and window size.
- Log parsing errors, with a sanitized sample line.
- Audio or TLS failures, with the server type and error message.

Open reports in [GitHub Issues](https://github.com/JeffTheNerdDev96/Adaptive-Underworld-Recon-Array/issues) using the Bug report, Feature request, or Question / support template.

### 2. Parser Samples

Submit sanitized samples of the following. Remove character names and any personal information.

- D-Scan results, including mixed or unusual formats.
- EFT fittings with faction or deadspace modules.
- Intel chat lines, including alliance shorthand and unusual channel names.
- Chat and gamelog excerpts in other languages or custom formats.

### 3. Code and Documentation

- Keep changes consistent with the existing module structure. See [DEVELOPER.md](DEVELOPER.md).
- Run the unit tests from the repository root before opening a pull request:

  ```bash
  cargo test --locked --manifest-path Adaptive-Underworld-Recon-Array/Cargo.toml
  ```

- If you have the local integration-test crate, also run it as described in [Developer Guide: Tests and Debugging](DEVELOPER.md#tests-and-debugging).
- Update the documentation when behavior changes: README, USER_GUIDE, DEVELOPER, SECURITY, and CHANGELOG as applicable.

---

## License

By contributing, you agree that your code, documentation, heuristics, and assets are licensed under the [GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](LICENSE).
