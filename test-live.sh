#!/usr/bin/env bash
# Live test of the hyprfm plugin in the running Hyprland session.
# Builds the explorer + plugin, loads the plugin, exercises toggle()/open(),
# checks the results with hyprctl, then unloads. Log: test-live.log
cd "$(dirname "$0")"
LOG="$PWD/test-live.log"; : > "$LOG"
say() { echo "$*" | tee -a "$LOG"; }
run() { say "\$ $*"; "$@" >>"$LOG" 2>&1; local r=$?; say "  -> exit $r"; return $r; }
clients() { hyprctl clients -j 2>/dev/null; }
count() { clients | grep -c '"class": "hyprfm"'; }

say "=== environment"
run hyprctl version
run pkg-config --modversion hyprland
for t in cargo g++ make jq grim bat chafa eza; do say "$t: $(command -v $t || echo MISSING)"; done

say "=== build explorer"
run cargo build --release || { say "FAIL: cargo build"; exit 1; }
mkdir -p "$HOME/.local/bin" && ln -sf "$PWD/target/release/hyprfm" "$HOME/.local/bin/hyprfm"

say "=== build plugin"
run make -C plugin clean
run make -C plugin all || { say "FAIL: plugin build"; exit 1; }
run make -C plugin test

say "=== load plugin"
hyprctl plugin unload "$PWD/plugin/hyprfm.so" >/dev/null 2>&1
run hyprctl plugin load "$PWD/plugin/hyprfm.so"
sleep 1
run hyprctl plugin list
run hyprctl hyprfm
# point the plugin at the absolute binary path (Hyprland's PATH may not include ~/.local/bin)
run hyprctl dispatch "hl.config({ plugin = { hyprfm = { binary = \"$PWD/target/release/hyprfm\" } } })"
pkill -x hyprfm 2>/dev/null; sleep 0.5

say "=== toggle() #1: should spawn hyprfm on special:hyprfm, floating"
run hyprctl dispatch 'hl.plugin.hyprfm.toggle()'
for i in $(seq 1 20); do [ "$(count)" -ge 1 ] && break; sleep 0.3; done
sleep 1
say "hyprfm windows: $(count)"
clients | jq '.[] | select(.class=="hyprfm") | {class, workspace: .workspace.name, floating, size, at}' >>"$LOG" 2>&1
hyprctl monitors -j | jq '.[] | {name, specialWorkspace}' >>"$LOG" 2>&1
sleep 1; if command -v grim >/dev/null; then grim "$PWD/shot-1.png" && say "screenshot: shot-1.png"; else say "grim missing: no screenshot"; fi; sleep 6

say "=== toggle() #2: should hide the special workspace"
run hyprctl dispatch 'hl.plugin.hyprfm.toggle()'
sleep 1
hyprctl monitors -j | jq '.[] | {name, specialWorkspace}' >>"$LOG" 2>&1
sleep 1; if command -v grim >/dev/null; then grim "$PWD/shot-2.png" && say "screenshot: shot-2.png"; else say "grim missing: no screenshot"; fi; sleep 4

say "=== open(\"/tmp\"): should open a second, normal window at /tmp"
run hyprctl dispatch 'hl.plugin.hyprfm.open("/tmp")'
for i in $(seq 1 20); do [ "$(count)" -ge 2 ] && break; sleep 0.3; done
sleep 1
say "hyprfm windows: $(count)"
clients | jq '.[] | select(.class=="hyprfm") | {title, workspace: .workspace.name, floating, size}' >>"$LOG" 2>&1
sleep 1; if command -v grim >/dev/null; then grim "$PWD/shot-3.png" && say "screenshot: shot-3.png"; else say "grim missing: no screenshot"; fi; sleep 6

say "=== cleanup"
pkill -x hyprfm
run hyprctl plugin unload "$PWD/plugin/hyprfm.so"
say "=== DONE"
