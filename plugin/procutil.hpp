// Pure helpers (no Hyprland deps) so they can be unit-tested on any machine.
#pragma once

#include <filesystem>
#include <format>
#include <fstream>
#include <string>
#include <sys/types.h>

namespace hyprfm {

    // Single-quote a string for /bin/sh.
    inline std::string shQuote(const std::string& s) {
        std::string out = "'";
        for (char c : s) {
            if (c == '\'')
                out += "'\\''";
            else
                out += c;
        }
        return out + "'";
    }

    inline std::string expandHome(const std::string& p) {
        const char* home = std::getenv("HOME");
        if (!home)
            return p;
        if (p == "~")
            return home;
        if (p.starts_with("~/"))
            return std::string{home} + p.substr(1);
        return p;
    }

    // Follow the newest child process chain (terminal -> shell -> program)
    // and return the working directory of the deepest one.
    // "/" or an unreadable cwd falls back to $HOME (e.g. browsers report "/").
    inline std::string deepestCwd(pid_t pid, const std::string& procRoot = "/proc") {
        const char* homeEnv = std::getenv("HOME");
        const std::string home = homeEnv ? homeEnv : "/";
        if (pid <= 0)
            return home;

        pid_t cur = pid;
        for (int depth = 0; depth < 16; ++depth) {
            std::ifstream f(std::format("{}/{}/task/{}/children", procRoot, cur, cur));
            std::string   tok, last;
            while (f >> tok)
                last = tok;
            if (last.empty())
                break;
            try {
                cur = std::stoi(last);
            } catch (...) { break; }
        }

        std::error_code ec;
        auto            cwd = std::filesystem::read_symlink(std::format("{}/{}/cwd", procRoot, cur), ec);
        if (ec || cwd.empty() || cwd == "/")
            return home;
        return cwd.string();
    }

    inline std::string buildCommand(const std::string& binary, const std::string& path, const std::string& extraArgs = "") {
        std::string cmd = binary;
        if (!extraArgs.empty())
            cmd += " " + extraArgs;
        if (!path.empty())
            cmd += " " + shQuote(path);
        return cmd;
    }
}
