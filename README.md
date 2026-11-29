# Unofficial GlazeWM fork

> [!WARNING]
> **Do not contribute to this repository.** It does not accept issues or pull requests. Contribute to the official project instead: [glzr-io/glazewm](https://github.com/glzr-io/glazewm).

The official GlazeWM is at [github.com/glzr-io/glazewm](https://github.com/glzr-io/glazewm). This fork has no connection to glzr.io or the GlazeWM maintainers.

## Why this fork exists

I want to keep the project alive. Upstream has had no commits since April 2026, and many macOS fixes wait there as open pull requests. This fork collects those fixes so that GlazeWM stays usable on macOS in the meantime.

I plan to contact the upstream owner before I do more with this fork. Until then, it stays closed to outside contributions.

## Changes in this fork

- [#1](https://github.com/lull-software/glazewm/pull/1) brings in the macOS fixes from [michidk/glazewm](https://github.com/michidk/glazewm). It includes upstream pull requests #1434, #1435, #1445, #1458, #1463, #1464, #1466, and #1473.
- [#2](https://github.com/lull-software/glazewm/pull/2) stops the default config on macOS from starting Zebar.
- [#3](https://github.com/lull-software/glazewm/pull/3) shows the workspaces in the macOS menu bar, so the window manager runs without a separate status bar.

## Build from source

This fork has no releases. Build it with a Rust nightly toolchain:

```sh
cargo build --release
```

The binaries are `target/release/glazewm` and `target/release/glazewm-cli`. For configuration and keybindings, see the [official documentation](https://github.com/glzr-io/glazewm#readme).

## License

GPL-3.0, the same as upstream. See [LICENSE.md](LICENSE.md). The original code is by glzr.io and the GlazeWM contributors.
