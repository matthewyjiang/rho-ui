---
title: Requirements
---

- **Linux:** x86_64 with glibc 2.28 or later (Ubuntu 20.04, Debian 10, RHEL 8, Amazon Linux 2023 or newer), and Wayland or X11 with a working Vulkan driver. A server without a desktop, for [`rho-ui serve`](./browser), still needs `libxcb`, `libxkbcommon` and `libxkbcommon-x11` installed; without them the install script stops and names the command that installs them.
- **macOS:** Apple silicon.
- **Windows:** x86_64.
- **Other platforms:** build from source (see [Other platforms](./install#from-source)).

## Rho

Rho runs your sessions. Rho UI works with Rho 3 or later, and each newer Rho adds to what it can do. [Rho versions](./versions) lists what each release adds.

- **Rho UI doesn't need Rho to start.** On a machine without it, Rho UI's setup starts with **Install Rho**, which runs [Rho's own installer](https://matthewyjiang.github.io/rho/), and then connects. Rho UI starts the daemon itself when none is running.
- **Files, git and `gh` go through the daemon.** Files and Changes, file links, browsing folders to add a project, cloning one, leads and **No project** read a machine's files through its daemon, this machine's too. So do the sidebar's branches and project icons. A pull request's comments and merges run the machine's `gh` through it, and its pictures are fetched there. With a Rho too old for them (see [Older Rho versions](./versions-older)), sessions work without them, and the sidebar names projects by their folders.
- **A remote machine** reached over ssh needs its own Rho, which Rho UI offers to install. [What a remote machine needs](./machines#what-the-machine-needs) lists the rest.
