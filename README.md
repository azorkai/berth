<p align="center">
  <img src="docs/art/banner.png" width="800" alt="berth, a lightweight native Docker and Podman desktop GUI in Rust: the container list grouped by Compose project with live CPU and memory">
</p>

# berth

A lightweight native Docker and Podman desktop GUI written in Rust: a fast, Electron-free Docker Desktop dashboard alternative that shows your containers, logs, terminal, images, volumes and networks in one small window. berth connects to the engine you already run (Docker Engine, Podman, Colima, a remote host) and does not install or start one.

[![CI](https://github.com/azorkai/berth/actions/workflows/ci.yml/badge.svg)](https://github.com/azorkai/berth/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

<p align="center">
  <img src="docs/screens/containers.png" alt="berth container list grouped by Docker Compose project with live CPU and memory" width="900">
</p>

## Why berth

Docker Desktop bundles a VM, an updater, an account system and a web-based UI. If all you want is a clear view of what is running and a quick way to read logs or open a shell, that is a lot of weight. berth is one native executable (egui + OpenGL, no WebView, no Electron) that talks to the Docker Engine API over the socket or named pipe you already have.

- **Starts instantly and stays small.** One process, no embedded browser. Numbers are in [Memory use](#memory-use).
- **Works with what you have.** Docker Engine in WSL2 or on Linux, Podman, Colima, OrbStack, Rancher Desktop, Docker contexts, `DOCKER_HOST` over tcp/tls.
- **Windows, macOS and Linux** from the same code.
- **No account, no telemetry, no network calls of its own.** It only talks to the engine you point it at.

## Screenshots

| Logs | Terminal |
| --- | --- |
| <img src="docs/screens/logs.png" alt="Container logs with follow, search and ANSI colors"> | <img src="docs/screens/terminal.png" alt="Interactive shell inside a container"> |

| Images | Container overview |
| --- | --- |
| <img src="docs/screens/images.png" alt="Images with size, usage and pull progress"> | <img src="docs/screens/overview.png" alt="Container details with live CPU, memory and network charts"> |

| Home | System (light theme) |
| --- | --- |
| <img src="docs/screens/home.png" alt="Home dashboard with running counts and resource charts"> | <img src="docs/screens/system-light.png" alt="Engine info, disk usage and prune"> |

## Features

**Containers**
- List with state, image, published ports and uptime; filter by state and search by name, image, port or project.
- Grouped by Docker Compose project, collapsible.
- Live CPU, memory and network charts per container, using the same formulas as `docker stats`.
- Start, stop, restart, pause, unpause, kill and delete, one at a time or for a selection. Destructive actions ask first.
- Detail view with an overview, an inspect view (environment, mounts, networks, labels, ports and the raw JSON, all searchable) and a copy button.

**Logs**
- Follow mode, timestamps toggle, text filter with highlighted matches, copy visible lines.
- ANSI colors are rendered; stdout and stderr are kept apart.
- Bounded memory: the view keeps a ring buffer (20,000 lines by default, configurable) so a chatty container cannot grow the process without limit.

**Terminal**
- An interactive shell inside a running container, drawn with a real terminal emulator (`vt100`), so `top`, `vim`, colors and prompts work.
- The TTY is resized whenever the window changes, selection and copy, scrollback with the mouse wheel, bracketed paste.

**Images, volumes, networks**
- Images: size, tags, in use or not, pull with per-layer progress, delete, prune dangling or all unused.
- Volumes and networks: list with who uses them, create, delete, prune.

**System**
- Engine facts (version, API, OS, CPUs, memory, storage driver), `docker system df` style disk usage with a prune button per category.
- Engine list with automatic discovery, switch between engines, add your own address.
- Dark and light themes, keyboard shortcuts (`F1` shows them).

**Resilience**
- If the engine is not running, berth says so and shows how to start it for your platform, then reconnects by itself when it comes up.
- Errors from the engine are shown in plain words next to the action that caused them, never as a crash.

## Install

Download the archive for your system from the [Releases](https://github.com/azorkai/berth/releases) page, unpack it and run `berth` (`berth.exe` on Windows). Each archive has a SHA-256 file next to it.

Or build it yourself (see below). Install with Cargo:

```sh
cargo install --git https://github.com/azorkai/berth
```

## Connecting to your engine

berth looks for an engine in this order and lets you switch in the sidebar:

1. `DOCKER_HOST`, if set.
2. Your active Docker context (`docker context ls`) and the other contexts in `~/.docker/contexts`.
3. The default local endpoint: the named pipe `//./pipe/docker_engine` on Windows, `/var/run/docker.sock` and the rootless `$XDG_RUNTIME_DIR/docker.sock` on Linux and macOS, plus the Podman sockets.

berth connects to an engine that is already running. It does not start one.

**Windows: Docker Engine in WSL2 (no Docker Desktop).** Run the engine inside your WSL2 distribution and publish its API on the Windows side, for example by listening on `tcp://127.0.0.1:2375` (only on localhost) and then creating a context:

```sh
docker context create wsl --docker "host=tcp://127.0.0.1:2375"
docker context use wsl
```

berth picks the context up automatically, or add `tcp://127.0.0.1:2375` under System, Engines. Do not expose an unauthenticated engine port beyond localhost.

**Windows: Docker Desktop's engine.** If Docker Desktop is already running, its named pipe `//./pipe/docker_engine` is found as the default endpoint.

**Linux.** Start the daemon (`sudo systemctl start docker`) and make sure your user may use the socket (`docker` group). For rootless Docker use `systemctl --user start docker`.

**macOS: Colima, OrbStack, Rancher Desktop.** Start the VM (`colima start`); berth finds `~/.colima/default/docker.sock` through the Docker context Colima creates, or add the socket path under System, Engines.

**Podman.** Start the API socket: `systemctl --user start podman.socket` on Linux, or `podman machine start` on macOS and Windows. berth detects Podman and labels it as such.

**Remote engine.** Set `DOCKER_HOST=tcp://host:2376` (with `DOCKER_TLS_VERIFY=1` and `DOCKER_CERT_PATH` for TLS) or add the address under System, Engines. `ssh://user@host` is available when built with the `ssh` feature (`cargo build --release --features ssh`); it needs the OpenSSH client and is not available on Windows.

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| `Ctrl+1` to `Ctrl+6` | Home, Containers, Images, Volumes, Networks, System (`Cmd` on macOS) |
| `Ctrl+F` | Search on the current page |
| `Ctrl+R` | Refresh now |
| `Ctrl+Shift+L` | Switch light and dark theme |
| `Esc` | Close the container detail |
| `Delete` | Delete the selected containers (asks first) |
| `F1` | Show the list |

In the terminal tab every key goes to the shell; `Ctrl+1` to `Ctrl+6` still switch pages.

## Memory use

berth is a single native process. The table compares it with the Docker Desktop dashboard on the same machine. Values are working set, summed over all processes of the application, with the window open and idle (berth: the Home page).

| | Processes | Working set |
| --- | --- | --- |
| berth (release build, demo data, Windows 11) | 1 | 139 MB (`berth --measure --demo`, 8 s after start) |
| Docker Desktop dashboard | to be measured | to be measured |

Measure it yourself with `scripts/measure.ps1` (berth) and `scripts/measure.ps1 -Process "Docker Desktop"` (Docker Desktop). Docker Desktop's engine VM is not counted for either side: berth does not need one, and the engine runs the same containers whichever front end you use.

## Build from source

You need a recent stable Rust toolchain (1.95 or newer).

```sh
git clone https://github.com/azorkai/berth
cd berth
cargo build --release
./target/release/berth            # berth.exe on Windows
```

On Linux you also need the usual windowing development packages (`libxkbcommon-dev`, `libwayland-dev`, `libx11-dev`, `libgl1-mesa-dev`).

Try it without any engine:

```sh
cargo run --release -- --demo
```

Run the checks:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

`cargo test` includes UI tests that render with a GPU through `egui_kittest` and a fake Docker API served over a local socket; no Docker is needed. The screenshots in `docs/screens` are written by `BERTH_WRITE_SCREENS=1 cargo test --test screens`.

## How it works

The UI never talks to Docker directly. It reads a state object (`Core`) and sends intents; `Core` calls an `Engine` trait, implemented by the real engine client (built on [bollard](https://github.com/fussybeaver/bollard)) and by an in-memory fake used for tests, screenshots and `--demo`. Engine calls run on one background thread with a single-threaded async runtime, so the UI thread never waits on the network. Logs and terminal output are written into bounded buffers that the UI only reads.

## FAQ

**Is berth a Docker Desktop alternative?**
It is an alternative to the Docker Desktop *dashboard*: the window where you see and manage containers, images, volumes and networks. It does not ship an engine or a VM. Pair it with Docker Engine in WSL2, Colima, Podman or a Linux daemon.

**Does it work with Podman?**
Yes. berth uses the Docker-compatible API that Podman exposes and shows "Podman Engine" in the status bar when it detects it.

**Does berth start Docker for me?**
No. If the engine is not running, berth shows what to run for your system and reconnects as soon as it answers.

**Does it send anything to the internet?**
No. berth only connects to the engine address you use. There is no telemetry and no update check.

**Which platforms are supported?**
Windows 10 and 11, macOS (Apple silicon and Intel) and Linux (X11 and Wayland). Windows, macOS and Linux are all built and tested in CI.

**Why Rust and egui instead of Electron or Tauri?**
A native immediate-mode UI keeps the executable small and the memory flat: there is no browser engine to start and no JavaScript heap. The trade-off is a simpler widget set than a web UI.

**Can it manage Kubernetes or Swarm?**
No. berth covers single-engine containers, images, volumes and networks.

## Not affiliated

berth is an independent project. It is not affiliated with, endorsed by or sponsored by Docker, Inc. or Red Hat. Docker and Docker Desktop are trademarks of Docker, Inc.; Podman is a trademark of its owners. They are named here only to say which engines berth can talk to.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in berth by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
