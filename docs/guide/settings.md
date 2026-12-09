---
title: Settings
---

Rho UI's own settings live in `~/.config/rho-ui/settings`, apart from Rho's: they have to apply before the first frame, before any daemon answers. Rho's settings are saved in each machine's `~/.rho/config.toml`. Pages that depend on the machine have a **Machine** picker, since each machine has its own `gh`, sign-ins, worktrees and Rho config.

## Appearance

- **A theme for each mode.** Light and Dark each keep their own theme, and **System** shows the one that matches your desktop, switching when it does. Choosing a light theme while Rho UI is set to Dark switches it to Light.
- **Dark by default**, not System: on Linux Rho UI starts before the desktop says light or dark, and a desktop without a settings portal, such as bare sway or i3, never says.
- **The bundled themes** are Rho UI's own two and a selection of [GPUI Kit's](https://github.com/longbridge/gpui-kit/tree/main/themes): those with syntax colors of their own.

### Custom themes

Your own themes are files in the `themes` folder beside the settings file: `~/.config/rho-ui/themes` (`$XDG_CONFIG_HOME/rho-ui/themes`) on Linux and macOS, `%APPDATA%\rho-ui\config\themes` on Windows. Rho UI reads them at start and again whenever the folder changes, so a saved edit shows at once, on the theme in use too.

- **The format** is [GPUI Kit's theme file](https://github.com/longbridge/gpui-kit/tree/main/themes): a `themes` list, each with a `name`, a `mode` (`light` or `dark`), `colors`, and optionally `highlight` for syntax colors. Each name must differ from every other theme's, bundled ones included, so a Kit file that holds a bundled theme, such as its `gruvbox.json`, reads only once you take that theme out.
- **`extends`** names a theme to start from, bundled or custom, in any file. The theme's own keys go over that theme's, key by key inside `colors` and `highlight`, and it keeps that theme's `mode` unless it sets one. **Customize** in the theme palette writes such a file for the theme showing and opens it:

  ```json
  {
    "themes": [
      {
        "name": "Tokyo Night Custom",
        "extends": "Tokyo Night",
        "colors": { "background": "#1a1b26" }
      }
    ]
  }
  ```

- **A theme without `highlight`** and without `extends` gets Rho UI's own syntax colors for its mode.
- **Fonts, sizes, radii and shadows** in a theme file are left out: Rho UI's settings choose those.
- **A file that doesn't read**, such as one saved mid-edit, says why and where on the Appearance page, and its themes stay as they were when it last read. A file that hasn't read since Rho UI started offers no themes; a setting that names one of them shows Rho UI's own theme until it does. Keys Kit wouldn't use, such as a misspelt color, are listed under the file and otherwise skipped.
- **A folder made anew**, as some dotfile tools do, isn't watched any more: restart Rho UI to see its changes.
- **Other tools can write themes there too.** With [Dux Shell](https://github.com/duxlabs-dev/dux-shell), the [rho-ui-dux](https://github.com/matthewyjiang/rho-ui-dux) plugin keeps **Dux Dark** and **Dux Light** in step with your wallpaper's palette; choose them like any theme.
- **In the browser** (`rho-ui serve`), the themes come from the folder on the server's machine, read when the page opens; reload the page to see edits.

## Smooth scrolling

**System**, the default, follows your desktop's animation setting. On Windows that's **Settings → Accessibility → Visual effects → Animation effects**: with it off, scrolling jumps until you set Smooth scrolling to **On**.

## Source control

The Pull request panel's comments and merges run `gh`, through each machine's Rho daemon (Rho 3.11 or later). The daemon looks for it on `PATH`, then through your login shell, then among [mise](https://mise.jdx.dev)'s shims (`MISE_SHIMS_DIR`, else `shims` in mise's data folder, `~/.local/share/mise` by default); set **Program** if it lives elsewhere. A shim runs only when mise has a `gh` version to run, as from its global config. Reading the PR is Rho's job: each machine's Rho daemon finds `gh` on its own, whatever **Program** says. A Rho newer than 3.5.0 looks in the same places; Rho 3.4 and 3.5 check only their `PATH` and your login shell. Signing in to `gh` asks questions in a terminal, so run `gh auth login` in one on that machine.

`gh` prefers a token from a variable such as `GH_TOKEN` over its own sign-in, so when that token is refused, signing in again doesn't help: change the variable where it's set.

## Providers

Sign-ins belong to each machine's Rho, and reach its sessions at once.

- **Keys from the environment**, such as `ANTHROPIC_API_KEY`, count as signed in but can't be changed or signed out here. The page names the variable.
- **Account logins on a remote machine** use a device code, which works from any browser, where the provider offers one.
- **Sign-ins made in a terminal** show the next time the page opens.
- **A sign-out made elsewhere** shows only once a turn fails because of it. A session whose model isn't signed in still opens, and a message sent before you sign in fails, saying why.
- **Model lists** are fetched from each provider when you sign in, so a model released later doesn't show anywhere until you refresh them, from **Models** here or from a model search that finds nothing. A refresh uses the sign-ins of the machine it runs on and also reloads the models.dev catalog of model names and limits. When a provider's fetch fails, Rho keeps the list it had.
- **The credential store** is the OS keyring or a file in Rho's home, and the page can switch it. A daemon started over ssh often can't reach the Secret Service on Linux, so a remote machine may need the file store. `RHO_CREDENTIAL_STORE` in Rho's environment overrides the choice, and the page then shows the store without a picker.

## Rho

Rho's own settings, as each machine's daemon describes them, so settings a newer Rho adds show up without a new Rho UI. Depending on the setting, a change applies at once, from the next turn, or to new sessions only; a setting that waits for Rho to restart says so. While `config.toml` doesn't load, Rho keeps the last values that did, and the page shows why. If `config.toml` changed elsewhere since the page read it, Rho refuses the write and the page shows the settings as they are now.

A model setting lists the models that machine's Rho can run with its sign-ins, and the list follows each sign-in and sign-out. If Rho can't list them, the page says why and shows the model without a picker. A Rho too old to list them also shows the model alone: change it with `/config` in Rho's terminal UI.

## The daemon

**Settings → About** shows each machine's daemon, with **Restart** and **Stop**.

- **Restart** cuts running turns short. They carry on afterwards, but background processes stop.
- **Stop** sticks: Rho UI won't start that daemon again by itself until you press **Start** or Rho UI restarts.
- **Both disconnect every other client** of that daemon, such as Rho's terminal UI or another Rho UI. Before you confirm, they say how many, if the daemon runs Rho 3.9 or later.
- **A daemon too old for Rho UI** refuses to connect. **Updates** offers to update Rho there, or to restart the daemon into the newer Rho installed there. On a remote machine, that takes Rho 3.9 or later installed there when the daemon is busy: with an older Rho, Rho UI can only show Rho's message with **Retry**.
- **A daemon newer than Rho UI** refuses to connect too, and **Updates** says to update Rho UI.
- **A daemon of another build**, such as one built from source, speaks the same protocol, but some requests may fail. The sidebar warns until you close the warning or turn off **Warn about other builds** in About.

## Updating Rho

Rho UI checks each machine for a newer Rho when it connects, at most once an hour, because GitHub allows 60 unauthenticated requests an hour. **Updates**, in the sidebar and in **Settings → About**, updates Rho on each machine you leave checked, the way it was installed. On this computer, Rho's daemon runs the update when it can (Rho 3.11 or later); with an older daemon, or none running, Rho UI runs `rho update`, as it does on a machine over ssh. When the update needs a terminal, as pacman's `sudo` does, Rho UI shows the command to copy instead. So does Rho on Windows before 3.10, which only prints its update, and a Cargo or mise install of Rho there.

A Scoop install on this computer updates without a terminal from Rho 3.16, while no Rho program runs from Scoop's folder, such as `rho` in a terminal or the bridge (`rho daemon serve --http`): Scoop skips an app while one does, so Rho UI shows the command until they're closed. A global Scoop install (`scoop install -g`) always needs an administrator's terminal.

After an update, the daemon keeps running the old Rho until nothing would be cut short, and Rho UI connects again by itself once it restarts. **Restart now** in its row doesn't wait. A Rho too old for `rho update --check` gets no offer: update it once by hand.

## More settings

<!-- Each id below is an old section anchor of this page, kept so old links land near what they meant: keep them. -->

- <a id="mcp-hooks" href="./mcp-servers">MCP servers</a> and <a href="./hooks">hooks</a>
- <a id="plugins" href="./plugins">Plugins</a>
- <a id="agents" href="./agent-definitions">Agent definitions</a>
- <a href="./project-trust">Trusting a project</a>
