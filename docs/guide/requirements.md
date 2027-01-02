---
title: Requirements
---

- **Linux:** x86_64 with glibc 2.28 or later, and the `libxcb`, `libxkbcommon` and `libxkbcommon-x11` libraries. Without them the install script stops and names the command that installs them.
  - **[`rho-ui serve`](./browser)** needs nothing more. It was tried on Amazon Linux 2023, AlmaLinux 8, Debian 10 and Ubuntu 20.04.
  - **The desktop window** also needs Wayland or X11, and a recent enough graphics driver. It was tried, drawing in software, on Ubuntu 24.04, Amazon Linux 2023 and Rocky Linux 8. Rocky Linux also needed `mesa-libEGL` and `mesa-dri-drivers`. Ubuntu 20.04's own software driver is too old: the window doesn't open, and `rho-ui` run in a terminal says "No GPU adapter found that can configure the display surface".
- **macOS:** Apple silicon.
- **Windows:** x86_64.
- **Other platforms:** build from source (see [Other platforms](./install#from-source)).

## Rho

Rho runs your sessions. Rho UI works with Rho 4 or later, and each newer Rho adds to what it can do. Rho UI 0.42 and older work with Rho 3. [Rho versions](./versions) lists what each release adds.

- **Rho UI doesn't need Rho to start.** On a machine without it, Rho UI's setup starts with **Install Rho**, which runs [Rho's own installer](https://matthewyjiang.github.io/rho/), and then connects. Rho UI starts the daemon itself when none is running.
- **Files, git and `gh` go through the daemon.** Files and Changes, file links, browsing folders to add a project, cloning one, leads and **No project** read a machine's files through its daemon, this machine's too. So do the sidebar's branches and project icons. A pull request's comments and merges run the machine's `gh` through it, and its pictures are fetched there. With a Rho too old for them (see [Older Rho versions](./versions-older)), sessions work without them, and the sidebar names projects by their folders.
- **A remote machine** reached over ssh needs its own Rho, which Rho UI offers to install. [What a remote machine needs](./machines#what-the-machine-needs) lists the rest.
