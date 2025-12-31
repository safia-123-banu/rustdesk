# Building RustDesk CLI for macOS

## Summary

A new CLI command has been added to RustDesk that allows connecting to remote desktops from the terminal.

## New CLI Command

The new `--remote-desktop` command accepts:
- `--remote-desktop <REMOTE_ID>`: The remote desktop ID to connect to
- `--id-server <ID_SERVER>`: The ID server address (required)
- `--relay-server <RELAY_SERVER>`: Optional relay server address
- `--key <KEY>`: Encryption key

### Usage Example

```bash
./target/release/rustdesk --remote-desktop <remote-id> --id-server <server> --key <key>
```

## Building the Binary

### Prerequisites

1. Install vcpkg and dependencies:
```bash
cd ~
git clone https://github.com/microsoft/vcpkg
cd vcpkg
git checkout 2023.04.15
./bootstrap-vcpkg.sh
export VCPKG_ROOT=$HOME/vcpkg
./vcpkg install libvpx libyuv opus aom --triplet arm64-osx
```

2. Install system dependencies:
```bash
brew install nasm
```

### Build Command

```bash
cd /Users/safiabanu/rustdesk
export VCPKG_ROOT=$HOME/vcpkg
cargo build --release --features cli
```

The binary will be located at: `target/release/rustdesk`

## Features

The CLI tool:
- Connects to remote desktop using ID server, relay server, and key
- Displays connection status and peer information
- Shows remote desktop details (hostname, username, platform, displays)
- Handles authentication and password prompts
- Supports Ctrl+C to disconnect

## Implementation Details

- New `TerminalSession` struct in `src/cli.rs` that implements the `Interface` trait
- New `connect_remote_desktop` function that handles the connection
- Updated `main.rs` with new CLI arguments using clap
- Uses `ConnType::DEFAULT_CONN` for remote desktop connections

