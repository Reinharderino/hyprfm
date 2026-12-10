-- ── hyprfm integration (Hyprland >= 0.57, Lua config) ─────────────────
-- Add to ~/.config/hypr/hyprland.lua
--
-- 1) Load the plugin, choosing ONE of these:
--    a) hyprpm (builds the plugin + explorer and keeps them matched to your Hyprland):
--         hyprpm add https://github.com/<you>/hyprfm   (or a local path)
--         hyprpm enable hyprfm
hl.permission("/usr/(bin|local/bin)/hyprpm", "plugin", "allow")
hl.on("hyprland.start", function()
    hl.exec_cmd("hyprpm reload -n")
end)
--    b) or load a .so you built yourself (make -C plugin):
-- hl.plugin.load("/path/to/hyprfm/plugin/hyprfm.so")

-- 2) Plugin options and binds.
-- Hyprland parses this file BEFORE plugins load, then reloads it once they have
-- loaded. Calling hl.plugin.hyprfm while it is still nil would abort the rest of
-- this file, so everything plugin-specific lives inside this guard.
if hl.plugin.hyprfm then
    hl.config({
        plugin = {
            hyprfm = {
                binary            = "hyprfm",  -- or "~/.local/bin/hyprfm"
                app_id            = "hyprfm",
                special_workspace = "hyprfm",  -- used by toggle()
                style_windows     = true,      -- float + size + center on open
                width             = 0.72,      -- fraction of the monitor
                height            = 0.78,
                follow_cwd        = true,      -- open where the focused terminal is
            },
        },
    })

    -- hl.plugin.hyprfm.* return dispatchers, exactly like hl.dsp.*
    hl.bind("SUPER + E",         hl.plugin.hyprfm.toggle())             -- dropdown explorer
    hl.bind("SUPER + SHIFT + E", hl.plugin.hyprfm.open())               -- new window at focused cwd
    hl.bind("SUPER + ALT + E",   hl.plugin.hyprfm.open("~/Downloads"))
else
    -- Plugin not loaded (yet, or not installed): the explorer still works as a plain app.
    hl.bind("SUPER + E", hl.dsp.exec_cmd("hyprfm"))
    hl.window_rule({ name = "hyprfm-float", match = { class = "^hyprfm$" }, float = true, center = true })
end

-- From scripts / other tools:
--   hyprctl dispatch 'hl.plugin.hyprfm.toggle()'
--   hyprctl hyprfm                      -- plugin status
--   f=$(hyprfm --pick ~/Pictures) && swww img "$f"
