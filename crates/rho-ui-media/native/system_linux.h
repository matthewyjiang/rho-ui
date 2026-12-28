#pragma once
#include <cstdio>
#include <dlfcn.h>
#include <type_traits>

// Where distributions put x86-64 libraries, all writable by root alone.
// Full paths, never a search: LD_LIBRARY_PATH, the working folder and folders
// a user can write to must not choose the library. The libraries it needs in
// turn resolve as they do for any program.
constexpr const char *debian = "/usr/lib/x86_64-linux-gnu"; // And Ubuntu.
constexpr const char *lib64 = "/usr/lib64"; // Fedora, RHEL and openSUSE.
constexpr const char *arch = "/usr/lib";

class Library {
    void *handle = nullptr;
public:
    // Null for a missing library, and for a 32-bit one, as in Fedora's /usr/lib.
    bool open(const char *folder, const char *file) {
        char path[96];
        int n = snprintf(path, sizeof path, "%s/%s", folder, file);
        // A worker can dlclose while exit() is about to call a library's destructor.
        // Keep its code and dependencies mapped through process exit.
        if (n > 0 && size_t(n) < sizeof path) handle = dlopen(path, RTLD_LOCAL | RTLD_NOW | RTLD_NODELETE);
        return handle;
    }
    Library() = default;
    Library(const Library &) = delete;
    Library &operator=(const Library &) = delete;
    ~Library() { if (handle) dlclose(handle); }
    template<class F> F *load(const char *name) const {
        return handle ? reinterpret_cast<F *>(dlsym(handle, name)) : nullptr;
    }
};
