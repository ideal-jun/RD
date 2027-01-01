<p align="center">
  <img src="assets/redis-desk.png" width="96" height="96" alt="RD">
</p>
<h1 align="center">RD</h1>
<p align="center"><a href="README.md" lang="zh-CN">简体中文</a> · <strong>English</strong></p>
<p align="center"><strong>A Redis desktop client built with Rust and GPUI</strong></p>
<p align="center">
  <a href="https://github.com/ideal-jun/RD/releases/latest">Download the latest release</a> ·
  <a href="docs/guide.md">User guide (中文)</a> ·
  <a href="docs/redis-learning.md">Learning Center (中文)</a> ·
  <a href="https://github.com/ideal-jun/RD/issues">Report an issue</a> ·
  <a href="LICENSE">MIT</a>
</p>

Browse keys, edit data, debug messages, and monitor Redis in one window. Each connection and database keeps its own tabs, filters, and drafts. You can also practice commands offline without a Redis server.

RD defaults to Simplified Chinese. Open the gear menu at the top right of Home or the bottom left of the workspace. Under **Language** (界面语言), select **English** or **简体中文**. RD remembers your choice.

**RD supports Redis 5.0 and later.** Click a node’s version in Monitor to inspect command availability. Redis 5 string updates and pre-6.2 copies require scripting. Recovery snapshots require Redis 7.0 or later. Editing expiring hash fields requires Redis 8.0 or later to retain their TTL.

![RD workspace with a directory tree on the left and an editable Redis hash on the right](docs/screenshots/editor.jpg)

## Download v1.3.0

If you use v1.2.1 or earlier, install v1.3.0 manually. For future releases, open **Settings → Software update**. Windows installer users can restart to update.

| Platform | Architecture | Download | Getting started |
| --- | --- | --- | --- |
| macOS | Apple Silicon | [DMG](https://github.com/ideal-jun/RD/releases/download/v1.3.0/RD-v1.3.0-macos-arm64.dmg) | Drag RD into Applications. |
| macOS | Intel | [DMG](https://github.com/ideal-jun/RD/releases/download/v1.3.0/RD-v1.3.0-macos-x86_64.dmg) | Drag RD into Applications. |
| Windows | x64 | [Installer](https://github.com/ideal-jun/RD/releases/download/v1.3.0/RD-v1.3.0-windows-x86_64-setup.exe) · [Portable ZIP](https://github.com/ideal-jun/RD/releases/download/v1.3.0/RD-v1.3.0-windows-x86_64.zip) | The installer creates a desktop shortcut by default. For the portable version, extract the ZIP and open `RD.exe`. |
| Linux | x64 | [DEB](https://github.com/ideal-jun/RD/releases/download/v1.3.0/RD-v1.3.0-linux-x86_64.deb) | Run `sudo apt install ./RD-v1.3.0-linux-x86_64.deb` from your download directory. |

[Release notes](https://github.com/ideal-jun/RD/releases/tag/v1.3.0) · [SHA-256 checksums](https://github.com/ideal-jun/RD/releases/download/v1.3.0/SHA256SUMS) · [v1.0.0 platform test report (中文)](docs/release-v1.md)

The macOS releases are signed with Developer ID and notarized by Apple. The Windows builds are unsigned. Your operating system may warn that it cannot verify the publisher. The Linux package was tested on Ubuntu 24.04.

## First steps

- **Connect to Redis.** Create a connection on the home screen and enter your server address and credentials. RD supports standalone Redis, Sentinel, Cluster, TLS, and SSH tunnels. Production connections open in read-only mode. Temporarily unlock them to make changes.
- **Explore sample data.** Run the demo script below, search for `order:*`, and open an order. Switch databases to compare the same key in two databases.
- **Practice offline.** Press F1 to open the Learning Center. Type `SET hello RD`, press Enter, then run `GET hello`. The practice terminal keeps its data separate from live connections.

## Screenshots

Click any image to see it at full size. All screenshots use an isolated local demo instance.

| Live monitoring | Large key detection |
| --- | --- |
| [![Memory, client count, and commands per second](docs/screenshots/monitor.jpg)](docs/screenshots/monitor.jpg) | [![Find large keys by memory usage or element count](docs/screenshots/keys.jpg)](docs/screenshots/keys.jpg) |
| **Memory analysis** | **Offline Learning Center** |
| [![Memory usage by data type](docs/screenshots/memory.jpg)](docs/screenshots/memory.jpg) | [![Redis command reference and interactive terminal](docs/screenshots/learn.jpg)](docs/screenshots/learn.jpg) |

### Editing and recovery

- Inspect strings, hashes, lists, sets, sorted sets, streams, and RedisJSON documents. Switch between directory and flat views, filter by TTL, paste multiple rows, find and replace text, import or export data, and copy keys between instances.
- RD checks for concurrent changes when you save. If a key expires or another client deletes it, RD keeps your draft and lets you decide whether to recreate the key.
- Use the operation log to verify writes. For eligible operations, RD can restore an in-memory snapshot after checking the current value and expiration time again. Snapshots have size and time limits. Keep separate backups of important data.

### Commands and messages

The console supports Tab completion and command history. Publish messages, subscribe to channels or patterns, and inspect stream consumer groups, consumers, and pending entries. To investigate latency, check the slow log, connected clients, and large keys.

## Run from source

Install stable Rust and your platform's build tools. On macOS, install Xcode and CMake. On Windows, install MSVC and the Windows SDK. For Linux dependencies, see the [build workflow](.github/workflows/desktop.yml).

```sh
git clone https://github.com/ideal-jun/RD.git
cd RD
cargo run --locked
```

With Python 3, `redis-server`, and `redis-cli` on your PATH, you can start a demo instead. The script starts a disposable Redis instance on a random loopback port and cleans it up when you close the window.

```sh
python3 tests/demo.py --workspace --ops
```

## Development and releases

[User and developer guide (中文)](docs/guide.md) · [Build and release workflow (中文)](docs/publishing.md) · [MIT license](LICENSE)

When reporting an issue, include the RD version, operating system, and steps to reproduce it. Remove credentials, private addresses, and production data before posting.
