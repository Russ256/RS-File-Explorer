# Working on RS File Explorer

How to build the app, how pull requests are checked, and how a new version is released.
[CLAUDE.md](CLAUDE.md) describes how the code is organized.

## Building

Install Rust from <https://rustup.rs> (with the MSVC toolchain, which brings the Windows SDK's
resource compiler used to embed the app icon), then:

```
cargo build --release
```

The program is at `target\release\rs-file-explorer.exe`. Run it straight away with `cargo run --release`.

Run the tests with `cargo test`.

The app icon is `assets/icon.ico`, drawn by `assets/make_icon.py` (needs Pillow).

## Low memory by design

The explorer uses the Win32 TreeView and ListView controls that are part of Windows, rather
than a GUI framework, so there is no GPU renderer or font atlas to load:

- Icons come from the system image list that Windows already has in memory.
- Tree branches are read only when you expand them, and the tree keeps no copy of folder paths.
- The contents list runs in virtual mode: it stores no text, and formats each visible cell
  only when it is drawn. Only one compact record per item in the current folder is kept.
- Thumbnails and big icons are made only for items that are drawn, and only in the views that
  show them. They are kept up to a limit of 32 MB, and dropped on leaving the folder.
- The release build is optimized for size (under 1 MB) and needs only Windows' own DLLs.

## Checks and reviews

GitHub checks the formatting, unit tests (on Linux and Windows) and Clippy for each pull request,
and again when it is merged (`.github/workflows/ci.yml`).

Claude reviews each pull request when it is opened or marked ready for review
(`claude-review.yml`), and then shows in its Reviewers list. If it is opened with conflicts, the
review comes when they are resolved. Claude doesn't review drafts, pull requests from forks, or
pull requests that change `claude-review.yml` itself. To have it look again after changes, comment
`@claude review`. Mention `@claude` in a pull request or issue to ask it a question or have it change
the code (`claude.yml`). Only people who can write to the repository can do that, and not on pull
requests from forks. If the branch is pushed to after the comment but before Claude has fetched it,
the run stops with an error: comment again.

The reviews need two things set up once:

1. The [Claude GitHub App](https://github.com/apps/claude), installed on the repository.
2. A repository secret called `CLAUDE_CODE_OAUTH_TOKEN` (Settings, Secrets and variables,
   Actions), holding the token that `claude setup-token` prints. Reviews then count towards that
   Claude subscription's usage limits.

## Releasing

On GitHub, open the Actions tab, pick Release, click Run workflow and type the new version, such
as `0.2.0`. GitHub then tests and builds `main` on Windows, and publishes
`rs-file-explorer.exe` on the Releases page, tagged `v0.2.0`, with a list of the pull requests
merged since the last release.

The version in `Cargo.toml` is only for builds made by hand: the workflow uses the one typed in,
and doesn't change the file.
