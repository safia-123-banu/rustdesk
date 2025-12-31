#!/bin/bash
# Build script for RustDesk CLI on macOS

set -e

echo "🔧 Setting up build environment..."

# Set vcpkg root
export VCPKG_ROOT=$HOME/vcpkg

# Check if vcpkg dependencies are installed
if [ ! -d "$VCPKG_ROOT/installed/arm64-osx/lib" ]; then
    echo "📦 Installing vcpkg dependencies (this may take 10-30 minutes)..."
    cd $VCPKG_ROOT
    ./vcpkg install libvpx libyuv opus aom --triplet arm64-osx
    echo "✅ vcpkg dependencies installed"
else
    echo "✅ vcpkg dependencies already installed"
fi

# Build RustDesk CLI
echo "🔨 Building RustDesk CLI..."
cd "$(dirname "$0")"
export VCPKG_ROOT=$HOME/vcpkg
cargo build --release --features cli

echo ""
echo "✅ Build complete! Binary location:"
echo "   $(pwd)/target/release/rustdesk"
echo ""
echo "📖 Usage:"
echo "   ./target/release/rustdesk --remote-desktop <REMOTE_ID> --id-server <ID_SERVER> --key <KEY>"

