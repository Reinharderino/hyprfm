#!/usr/bin/env bash
# Installs the hyprfm launcher: icon + .desktop entry (app menus, wofi/anyrun,
# taskbar window icon), and pins it in nwg-dock-hyprland if you use it.
# For Waybar it prints a module to paste (it never edits your Waybar config).
set -euo pipefail
cd "$(dirname "$0")/.."

BIN="$HOME/.local/bin/hyprfm"
[ -x "$BIN" ] || { echo "hyprfm binary not found at $BIN — run: cargo build --release && install -Dm755 target/release/hyprfm $BIN"; exit 1; }

# 1) icon (scalable + a few PNG sizes when a converter is available)
install -Dm644 extras/hyprfm.svg "$HOME/.local/share/icons/hicolor/scalable/apps/hyprfm.svg"
if command -v rsvg-convert >/dev/null; then
  for s in 32 48 64 128 256; do
    mkdir -p "$HOME/.local/share/icons/hicolor/${s}x${s}/apps"
    rsvg-convert -w $s -h $s extras/hyprfm.svg -o "$HOME/.local/share/icons/hicolor/${s}x${s}/apps/hyprfm.png"
  done
fi
gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true
echo "✓ icon installed"

# 2) desktop entry, pointing at the absolute binary so it works without PATH tweaks
mkdir -p "$HOME/.local/share/applications"
sed "s|^Exec=hyprfm|Exec=$BIN|" extras/hyprfm.desktop > "$HOME/.local/share/applications/hyprfm.desktop"
update-desktop-database "$HOME/.local/share/applications" >/dev/null 2>&1 || true
echo "✓ desktop entry installed (app menu / launchers / taskbar icon)"

# 3) nwg-dock-hyprland: pin it (the dock keeps pinned app ids in this file)
PIN="${XDG_CACHE_HOME:-$HOME/.cache}/nwg-dock-pinned"
if command -v nwg-dock-hyprland >/dev/null || [ -f "$PIN" ]; then
  touch "$PIN"
  if ! grep -qx "hyprfm" "$PIN"; then
    echo "hyprfm" >> "$PIN"
    echo "✓ pinned in nwg-dock-hyprland (restart the dock if the icon does not appear yet)"
  else
    echo "✓ already pinned in nwg-dock-hyprland"
  fi
fi

# 4) Waybar: print a ready-to-paste module
if command -v waybar >/dev/null; then
  cat <<'EOF'

── Waybar ───────────────────────────────────────────────────────────────
Add "custom/hyprfm" to modules-left/right in ~/.config/waybar/config(.jsonc), and this block:

"custom/hyprfm": {
    "format": "󰉋",
    "tooltip-format": "hyprfm — left: dropdown · right: new window",
    "on-click": "hyprctl dispatch 'hl.plugin.hyprfm.toggle()' || hyprfm",
    "on-click-right": "hyprfm"
},

Optional style (~/.config/waybar/style.css):
#custom-hyprfm { color: #cba6f7; padding: 0 10px; font-size: 16px; }
(the 󰉋 glyph needs a Nerd Font in Waybar; use "📁" otherwise)
EOF
fi
echo
echo "Done."
