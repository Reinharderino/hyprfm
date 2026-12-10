// Unit tests for the Hyprland-independent helpers. Build: make -C plugin test
#include "procutil.hpp"

#include <cassert>
#include <cstdio>
#include <cstdlib>
#include <sys/wait.h>
#include <unistd.h>

int main() {
    using namespace hyprfm;
    setenv("HOME", "/home/test", 1);

    assert(shQuote("a b") == "'a b'");
    assert(shQuote("it's") == "'it'\\''s'");
    assert(expandHome("~") == "/home/test");
    assert(expandHome("~/x") == "/home/test/x");
    assert(expandHome("/abs") == "/abs");
    assert(buildCommand("hyprfm", "/tmp/my dir") == "hyprfm '/tmp/my dir'");
    assert(buildCommand("hyprfm", "/tmp", "--pick") == "hyprfm --pick '/tmp'");

    // fake /proc: terminal(100) -> shell(200) -> nvim(300) in /work/project
    const std::string root = "/tmp/hyprfm-fakeproc";
    std::filesystem::remove_all(root);
    for (int pid : {100, 200, 300})
        std::filesystem::create_directories(std::format("{}/{}/task/{}", root, pid, pid));
    std::ofstream(root + "/100/task/100/children") << "150 200 ";
    std::ofstream(root + "/200/task/200/children") << "300";
    std::ofstream(root + "/300/task/300/children") << "";
    std::filesystem::create_directories("/tmp/hyprfm-work/project");
    std::filesystem::create_directory_symlink("/tmp/hyprfm-work/project", root + "/300/cwd");
    std::filesystem::create_directory_symlink("/", root + "/200/cwd");
    assert(deepestCwd(100, root) == "/tmp/hyprfm-work/project");
    assert(deepestCwd(200, root) == "/tmp/hyprfm-work/project");
    assert(deepestCwd(999, root) == "/home/test"); // unreadable -> $HOME
    assert(deepestCwd(0, root) == "/home/test");

    // real /proc: a child shell sitting in /tmp
    pid_t child = fork();
    if (child == 0) {
        chdir("/tmp");
        execlp("sleep", "sleep", "2", nullptr);
        _exit(1);
    }
    usleep(200000);
    assert(deepestCwd(getpid()) == "/tmp");
    kill(child, SIGTERM);
    waitpid(child, nullptr, 0);

    std::filesystem::remove_all(root);
    std::puts("procutil: all tests passed");
    return 0;
}
