# Build the hyprfm Hyprland plugin. Requires Hyprland headers (hyprpm handles
# this automatically; manual builds need `pkg-config hyprland` to resolve).
ifeq ($(CXX),g++)
    EXTRA_FLAGS = --no-gnu-unique
else
    EXTRA_FLAGS =
endif

CXXFLAGS ?= -O2
CXXFLAGS += -shared -fPIC -std=c++26

all: hyprfm.so

hyprfm.so: main.cpp procutil.hpp
	$(CXX) $(CXXFLAGS) $(LDFLAGS) $(EXTRA_FLAGS) main.cpp -o hyprfm.so `pkg-config --cflags pixman-1 libdrm hyprland libinput libudev wayland-server xkbcommon lua`

test: test_procutil.cpp procutil.hpp
	$(CXX) -std=c++23 -O1 test_procutil.cpp -o test_procutil && ./test_procutil

clean:
	rm -f hyprfm.so test_procutil

.PHONY: all test clean
