#!/usr/bin/env bash
set -euo pipefail

cargo build --release
mkdir -p dist/linux/bin dist/linux/share/applications
cp target/release/apparea dist/linux/bin/apparea

cat > dist/linux/share/applications/apparea.desktop << 'EOF'
[Desktop Entry]
Type=Application
Name=AppArea
Comment=PlayStation Vita LiveArea 3D Application Launcher
Exec=apparea --toggle
Terminal=false
Categories=Utility;
StartupNotify=false
EOF

echo "Built Linux release package in dist/linux/"
