#!/usr/bin/env bash
# Build and install hyprfm for the current user.
set -euo pipefail
cd "$(dirname "$0")"

cargo build --release
install -Dm755 target/release/hyprfm "$HOME/.local/bin/hyprfm"
mkdir -p "$HOME/.config/hyprfm/themes"
cp -n themes/*.toml "$HOME/.config/hyprfm/themes/" 2>/dev/null || true
install -Dm644 extras/hyprfm.desktop "$HOME/.local/share/applications/hyprfm.desktop"

echo "✓ installed to ~/.local/bin/hyprfm"
echo "  config:  ~/.config/hyprfm/config.toml (created on first run)"
echo "  hyprland: see extras/hyprland.lua (plugin: hyprpm add <repo>)"
for p in bat chafa eza jq glow pdftotext mediainfo hexyl; do
  command -v "$p" >/dev/null || missing+=" $p"
done
[ -n "${missing:-}" ] && echo "  optional previewers not found:${missing}"
exit 0
