// hyprfm — Hyprland plugin (Hyprland >= 0.57, Lua config).
//
// Integrates the hyprfm file explorer into the compositor:
//   hl.plugin.hyprfm.toggle()      dropdown explorer on a special workspace
//   hl.plugin.hyprfm.open([path])  open hyprfm at <path> or at the cwd of the
//                                  focused window (terminal -> shell -> program)
//   hyprctl hyprfm                 status
// and styles hyprfm windows as they open (float, size, center) — no window
// rules needed. Like hl.dsp.*, the hl.plugin.hyprfm.* functions return a
// dispatcher, so they work with hl.bind() and `hyprctl dispatch`.

#define WLR_USE_UNSTABLE

#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/config/shared/actions/ConfigActions.hpp>
#include <hyprland/src/config/supplementary/executor/Executor.hpp>
#include <hyprland/src/config/values/types/BoolValue.hpp>
#include <hyprland/src/config/values/types/FloatValue.hpp>
#include <hyprland/src/config/values/types/StringValue.hpp>
#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/state/workspace/Resolver.hpp>
#include <hyprland/src/state/workspace/State.hpp>
#include <hyprland/src/workspace/HLWorkspace.hpp>
#include <hyprland/src/workspace/WorkspaceUtils.hpp>

extern "C" {
#include <lua.h>
}

#include "procutil.hpp"

namespace CA = Config::Actions;

inline HANDLE PHANDLE = nullptr;

static struct {
    SP<Config::Values::CStringValue> binary;
    SP<Config::Values::CStringValue> appId;
    SP<Config::Values::CStringValue> special;
    SP<Config::Values::CBoolValue>   style;
    SP<Config::Values::CFloatValue>  width;
    SP<Config::Values::CFloatValue>  height;
    SP<Config::Values::CBoolValue>   followCwd;
} cfg;

static bool g_pendingDropdown = false;

// ───────────────────────── helpers ─────────────────────────

static int pushOk(lua_State* L) {
    lua_newtable(L);
    lua_pushboolean(L, true);
    lua_setfield(L, -2, "ok");
    lua_pushboolean(L, false);
    lua_setfield(L, -2, "pass_event");
    return 1;
}

static int pushErr(lua_State* L, const std::string& msg) {
    lua_newtable(L);
    lua_pushboolean(L, false);
    lua_setfield(L, -2, "ok");
    lua_pushstring(L, ("hyprfm: " + msg).c_str());
    lua_setfield(L, -2, "error");
    return 1;
}

static PHLWINDOW findExplorer() {
    const auto ID = cfg.appId->value();
    for (const auto& w : Desktop::windowState()->windows()) {
        if (Desktop::View::validMapped(w) && w->metadata().appID() == ID)
            return w;
    }
    return nullptr;
}

static std::string focusedCwd() {
    if (!cfg.followCwd->value())
        return hyprfm::expandHome("~");
    const auto W = Desktop::focusState()->window();
    if (!W)
        return hyprfm::expandHome("~");
    return hyprfm::deepestCwd(W->backend().pid());
}

static PHLWORKSPACE specialWorkspace() {
    const auto TARGET = State::Workspace::resolver()->getWorkspaceTargetFromString(Workspace::specialWorkspaceAddressFromName(cfg.special->value()));
    if (!TARGET.valid() || TARGET.type != Workspace::eWorkspaceType::SPECIAL)
        return nullptr;
    auto ws = State::Workspace::state()->find(TARGET);
    if (!ws) {
        const auto MON = Desktop::focusState()->monitor();
        if (!MON)
            return nullptr;
        ws = State::Workspace::state()->create(TARGET, MON);
        if (ws)
            ws->ready();
    }
    return ws;
}

static bool spawnExplorer(const std::string& path) {
    const auto CMD = hyprfm::buildCommand(cfg.binary->value(), path);
    return Config::Supplementary::executor()->spawn(CMD).has_value();
}

static void styleWindow(PHLWINDOW w) {
    if (!cfg.style->value())
        return;
    const auto MON = w->m_monitor.lock();
    (void)CA::floatWindow(CA::TOGGLE_ACTION_ENABLE, w);
    if (MON) {
        const Vector2D SIZE = {MON->m_size.x * cfg.width->value(), MON->m_size.y * cfg.height->value()};
        (void)CA::resize(SIZE, false, w);
    }
    (void)CA::center(w);
}

// ───────────────────────── dispatchers ─────────────────────────

static int dspToggle(lua_State* L) {
    const auto WS = specialWorkspace();
    if (!WS)
        return pushErr(L, "could not resolve special workspace");

    const auto W = findExplorer();
    if (!W) {
        g_pendingDropdown = true;
        if (!spawnExplorer(focusedCwd())) {
            g_pendingDropdown = false;
            return pushErr(L, "failed to start " + cfg.binary->value());
        }
        return pushOk(L);
    }
    if (W->m_workspace != WS)
        (void)CA::moveToWorkspace(WS, true, W);
    const auto RES = CA::toggleSpecial(WS);
    if (!RES)
        return pushErr(L, RES.error().message);
    return pushOk(L);
}

static int dspOpen(lua_State* L) {
    std::string path;
    if (lua_isstring(L, lua_upvalueindex(1)))
        path = hyprfm::expandHome(lua_tostring(L, lua_upvalueindex(1)));
    else
        path = focusedCwd();
    if (!spawnExplorer(path))
        return pushErr(L, "failed to start " + cfg.binary->value());
    return pushOk(L);
}

// hl.plugin.hyprfm.toggle()  -> dispatcher
static int luaToggle(lua_State* L) {
    lua_pushcclosure(L, dspToggle, 0);
    return 1;
}

// hl.plugin.hyprfm.open([path]) -> dispatcher
static int luaOpen(lua_State* L) {
    if (lua_isstring(L, 1))
        lua_pushstring(L, lua_tostring(L, 1));
    else
        lua_pushnil(L);
    lua_pushcclosure(L, dspOpen, 1);
    return 1;
}

// ───────────────────────── plugin entry points ─────────────────────────

// Do NOT change this function.
APICALL EXPORT std::string PLUGIN_API_VERSION() {
    return HYPRLAND_API_VERSION;
}

APICALL EXPORT PLUGIN_DESCRIPTION_INFO PLUGIN_INIT(HANDLE handle) {
    PHANDLE = handle;

    const std::string HASH        = __hyprland_api_get_hash();
    const std::string CLIENT_HASH = __hyprland_api_get_client_hash();
    if (HASH != CLIENT_HASH) {
        HyprlandAPI::addNotification(PHANDLE, "[hyprfm] Version mismatch: rebuild the plugin (hyprpm update)", CHyprColor{1.0, 0.2, 0.2, 1.0}, 6000);
        throw std::runtime_error("[hyprfm] Version mismatch");
    }

    using namespace Config::Values;
    cfg.binary    = makeShared<CStringValue>("plugin:hyprfm:binary", "hyprfm executable (or full command prefix)", "hyprfm");
    cfg.appId     = makeShared<CStringValue>("plugin:hyprfm:app_id", "window class / app-id of the explorer", "hyprfm");
    cfg.special   = makeShared<CStringValue>("plugin:hyprfm:special_workspace", "special workspace used by toggle()", "hyprfm");
    cfg.style     = makeShared<CBoolValue>("plugin:hyprfm:style_windows", "float, size and center explorer windows when they open", true);
    cfg.width     = makeShared<CFloatValue>("plugin:hyprfm:width", "window width as a fraction of the monitor", 0.72F, SFloatValueOptions{.min = 0.2F, .max = 1.F});
    cfg.height    = makeShared<CFloatValue>("plugin:hyprfm:height", "window height as a fraction of the monitor", 0.78F, SFloatValueOptions{.min = 0.2F, .max = 1.F});
    cfg.followCwd = makeShared<CBoolValue>("plugin:hyprfm:follow_cwd", "open in the working directory of the focused window", true);
    for (const auto& v : std::initializer_list<SP<IValue>>{cfg.binary, cfg.appId, cfg.special, cfg.style, cfg.width, cfg.height, cfg.followCwd})
        HyprlandAPI::addConfigValueV2(PHANDLE, v);

    HyprlandAPI::addLuaFunction(PHANDLE, "hyprfm", "toggle", luaToggle);
    HyprlandAPI::addLuaFunction(PHANDLE, "hyprfm", "open", luaOpen);

    static auto P = Event::bus()->m_events.window.open.listen([](PHLWINDOW w) {
        if (!w || w->metadata().appID() != cfg.appId->value())
            return;
        styleWindow(w);
        if (g_pendingDropdown) {
            g_pendingDropdown = false;
            if (const auto WS = specialWorkspace()) {
                (void)CA::moveToWorkspace(WS, false, w);
                if (!w->onSpecialWorkspace() || !WS->visible())
                    (void)CA::toggleSpecial(WS);
            }
        }
    });

    static auto CMD = HyprlandAPI::registerHyprCtlCommand(PHANDLE, IPC::Socket1::SCommand{
        .name    = "hyprfm",
        .handler = [](const IPC::Socket1::SRequest&) -> IPC::Socket1::SResponse {
            const auto W = findExplorer();
            return std::format("hyprfm plugin 1.0\nbinary: {}\napp_id: {}\nspecial: special:{}\nexplorer window: {}\n", cfg.binary->value(), cfg.appId->value(),
                               cfg.special->value(), W ? W->metadata().title() : "none");
        },
    });

    HyprlandAPI::addNotification(PHANDLE, "[hyprfm] loaded — bind hl.plugin.hyprfm.toggle()", CHyprColor{0.8, 0.65, 0.97, 1.0}, 3000);
    return {"hyprfm", "Dropdown/cwd-aware integration for the hyprfm file explorer", "hyprfm", "1.0"};
}

APICALL EXPORT void PLUGIN_EXIT() {
    g_pendingDropdown = false;
}
