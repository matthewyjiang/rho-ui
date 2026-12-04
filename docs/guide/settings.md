# Settings

rho-ui's own settings live in `~/.config/rho-ui/settings`, apart from rho's: they have to apply before the first frame, before any daemon answers. rho's settings are saved in each machine's `~/.rho/config.toml`. Pages that depend on the machine have a **Machine** picker, since each machine has its own `gh`, sign-ins, worktrees and rho config.

## Appearance

- **A theme for each mode.** Light and Dark each keep their own theme, and **System** shows the one that matches your desktop, switching when it does. Choosing a light theme while rho-ui is set to Dark switches it to Light.
- **Dark by default**, not System: on Linux rho-ui starts before the desktop says light or dark, and a desktop without a settings portal, such as bare sway or i3, never says.
- **The bundled themes** are rho-ui's own two and a selection of [GPUI Kit's](https://github.com/longbridge/gpui-kit/tree/main/themes): those with syntax colors of their own.

### Custom themes

Your own themes are files in the `themes` folder beside the settings file: `~/.config/rho-ui/themes` (`$XDG_CONFIG_HOME/rho-ui/themes`) on Linux and macOS, `%APPDATA%\rho-ui\config\themes` on Windows. rho-ui reads them at start and again whenever the folder changes, so a saved edit shows at once, on the theme in use too.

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

- **A theme without `highlight`** and without `extends` gets rho-ui's own syntax colors for its mode.
- **Fonts, sizes, radii and shadows** in a theme file are left out: rho-ui's settings choose those.
- **A file that doesn't read**, such as one saved mid-edit, says why and where on the Appearance page, and its themes stay as they were when it last read. A file that hasn't read since rho-ui started offers no themes; a setting that names one of them shows rho-ui's own theme until it does. Keys Kit wouldn't use, such as a misspelt color, are listed under the file and otherwise skipped.
- **A folder made anew**, as some dotfile tools do, isn't watched any more: restart rho-ui to see its changes.
- **Other tools can write themes there too.** With [Dux Shell](https://github.com/duxlabs-dev/dux-shell), the [rho-ui-dux](https://github.com/matthewyjiang/rho-ui-dux) plugin keeps **Dux Dark** and **Dux Light** in step with your wallpaper's palette; choose them like any theme.
- **In the browser** (`rho-ui serve`), the themes come from the folder on the server's machine, read when the page opens; reload the page to see edits.

## Smooth scrolling

**System**, the default, follows your desktop's animation setting. On Windows that's **Settings → Accessibility → Visual effects → Animation effects**: with it off, scrolling jumps until you set Smooth scrolling to **On**.

## Source control

The Pull request panel's comments and merges run `gh`. rho-ui looks for it on `PATH`, then through your login shell, then among [mise](https://mise.jdx.dev)'s shims (`MISE_SHIMS_DIR`, else `shims` in mise's data folder, `~/.local/share/mise` by default); set **Program** if it lives elsewhere. A shim runs only when mise has a `gh` version to run, as from its global config. Reading the PR is rho's job: each machine's rho daemon finds `gh` on its own, whatever **Program** says. A rho newer than 3.5.0 looks where rho-ui does (`PATH`, your login shell, mise's shims); rho 3.4 and 3.5 check only their `PATH` and your login shell. Signing in to `gh` asks questions in a terminal, so run `gh auth login` in one on that machine.

rho-ui runs `gh` without a login shell. Variables such as `GH_TOKEN`, or a proxy set only in a login profile, don't reach it:

- **On this machine**, `gh` gets the environment rho-ui started with, from your desktop session.
- **On a remote machine**, set them in a file a plain ssh command's shell reads, such as `~/.zshenv`.

`gh` prefers a token from a variable such as `GH_TOKEN` over its own sign-in, so when that token is refused, signing in again doesn't help: change the variable where it's set.

## Providers

Sign-ins belong to each machine's rho, and reach its sessions at once.

- **Keys from the environment**, such as `ANTHROPIC_API_KEY`, count as signed in but can't be changed or signed out here. The page names the variable.
- **Account logins on a remote machine** use a device code, which works from any browser, where the provider offers one.
- **Sign-ins made in a terminal** show the next time the page opens.
- **Model lists** are fetched from each provider when you sign in, so a model released later doesn't show anywhere until you refresh them, from **Models** here or from a model search that finds nothing. A refresh uses the sign-ins of the machine it runs on and also reloads the models.dev catalog of model names and limits. When a provider's fetch fails, rho keeps the list it had.
- **The credential store** is the OS keyring or a file in rho's home, and the page can switch it. A daemon started over ssh often can't reach the Secret Service on Linux, so a remote machine may need the file store. `RHO_CREDENTIAL_STORE` in rho's environment overrides the choice, and the page then shows the store without a picker.

## Worktrees

**Remove** prunes the worktrees rho added for sessions, as `rho worktrees prune` does. A worktree can be removed once it is clean, merged into its checkout's current `HEAD`, and its session is idle. Branches are kept.

## Rho

rho's own settings, as each machine's daemon describes them, so settings a newer rho adds show up without a new rho-ui. Depending on the setting, a change applies at once, from the next turn, or to new sessions only; a setting that waits for rho to restart says so. While `config.toml` doesn't load, rho keeps the last values that did, and the page shows why. If `config.toml` changed elsewhere since the page read it, rho refuses the write and the page shows the settings as they are now.

A model setting lists the models that machine's rho can run with its sign-ins, and the list follows each sign-in and sign-out. If rho can't list them, the page says why and shows the model without a picker. A rho too old to list them also shows the model alone: change it with `/config` in rho's terminal UI.

## MCP & hooks

What each machine's rho sets up for its sessions: its MCP servers, from `config.toml` and plugins, and its hooks files, the user's `~/.rho/hooks.toml` and a project's `.rho/hooks.toml`.

- **Adding, editing, turning off or removing a server** changes `config.toml` on that machine, through its rho; rho-ui never writes the file itself. Servers are per machine: every session there can use them. A plugin's server goes with its plugin: turn the plugin off on Plugins.
- **Values never land in `config.toml`.** Each environment variable or header value you type goes to that machine's credential store (the OS keyring, unless rho is set to use its file), and the server's entry names it in `env_from_secret` or `headers_from_secret`. A value written into `config.toml` by hand is kept as it is unless you type over it, which moves it to the store. *From env* reads a variable of the environment rho runs in there instead. Removing a server deletes the values stored for it.
- **A server keeps its name, and so does each value it holds.** Stored values belong to their names, so to rename a server, add it again under the new name and remove the old one; to rename a value, remove it and add it again.
- **Paste config** reads the JSON a server's README gives for Claude, Cursor or VS Code, or a TOML `[mcp.servers]` table, and fills in Add server; nothing is saved until you save it. A paste that names several servers fills in the first: paste again for the others. A value written as `${VAR}` or `${env:VAR}` reads that variable. One that only stands for a value, such as `Bearer ${TOKEN}`, `$TOKEN`, `<YOUR_TOKEN>` or `your-api-key`, is left for you to type.
- **Test connection** starts the server as a session on that machine would, lists its tools and stops it. It saves nothing: values you typed are used for the test and stored only when you save. A server sign-in (OAuth) can't happen in a test; the first session that starts the server asks for it. From a server's menu it tests the server as saved.
- **Open sessions keep the servers they started with** until they reload. The notice after a change offers to reload the session on screen; reload others from their composer's plug mark. A reload waits while a turn runs.
- **Status comes from the session on screen, else from the last session to start the server.** When the session on screen runs on the machine shown, each server reads as that session sees it: connected with its tools, waiting for a key, or failed. Otherwise it reads as the last session on that machine found it when it started. The daemon forgets that when it restarts or a key stored for the server changes, and shows it only while the server's entry is as that session started it, so an edit hides it until a session starts the server again. Until then, an enabled server reads only as enabled. A server that connected then may have stopped answering since. A rho too old to keep it shows enabled or disabled only.
- **Project.** A project's plugins and hooks file apply only to sessions in it, so the page reads for one project, as Plugins does: the folder of the session or draft on screen when Settings opened (and its machine), else none, which lists your own alone. For a session in a worktree that's the worktree, whose hooks file the session loads, not the main checkout's; for a lead, the first project it works in. Pick another of that machine's projects to see what its sessions get.
- **Trusting a project.** rho loads a project's hooks file only when the environment rho-ui gives its sessions sets `RHO_TRUST_PROJECT_HOOKS=1`, and a project's plugins, with their MCP servers, only with `RHO_TRUST_PROJECT_PLUGINS=1`. Either trusts every project on that machine, not just one. On this machine that environment is the one rho-ui started with; on a remote machine, the login environment there. Restart rho-ui after changing it. An untrusted project's plugins show on Plugins as untrusted, and their MCP servers don't show here.
- **Secrets.** An HTTP server's URL shows without its user, password, query values or fragment, the usual places of a token, as `https://api.example.com/mcp?key=…`. A stdio server's command line shows as written: keep tokens in its environment, not its arguments.
- **Adding, editing, turning off or removing a hook** changes its hooks file on that machine, through its rho, which checks the whole file as a session would load it and refuses a change that would break it. A new hook goes in your file or, when the page reads for a project, the project's; a project's hook runs from the project's folder and must name its program by path (`./scripts/lint.sh`), and the project's file runs only once it's trusted. A hook's **Tools** are names or prefixes such as `mcp/github/*`, separated by commas; left empty, it runs for every tool. Its **Variables** are names, separated by commas, whose values it gets from rho's environment. A hook keeps its name and its file: to rename or move one, add it again and remove the old one. Comments in the file are kept.
- **A hook that runs before a tool can stop it.** rho waits for these hooks before the tool runs, and one that fails or runs out of time denies the tool call.
- **Open sessions keep the hooks they loaded** until they reload their hooks; a change applies to sessions started after it.
- **An invalid hooks file** stops every hook, the other file's too, until it's fixed. A file that doesn't parse can't be read hook by hook: fix your own with *Edit file…*, which saves only text rho would load, and a project's in the project.
- **Running a hook to try it isn't available yet**: rho has no way to run one outside a session.
- **A rho too old** to list them says so; update rho on that machine.

## Plugins

Agent plugins bring sessions skills, MCP servers and agent files. Each machine's rho has your plugins, in `~/.agents/plugins`, and each project's, in its `.agents/plugins`, which load only for sessions in that project, and only when it's trusted (see [MCP & hooks](#mcp-hooks) for the project the page reads and how to trust one).

- **New sessions only.** Adding, enabling, updating or removing a plugin changes what sessions opened afterwards load. Open sessions keep what they loaded.
- **Same name.** A trusted project's plugin takes the place of yours of the same name in sessions there.
- **Where it runs.** A path names a folder on that machine, never this one; a copy keeps the folder as it was, a link follows its edits. A git URL, including a GitHub link to a branch or a folder, is fetched by `git` on that machine, and so is every update. git can't prompt there, and rho refuses a URL with a password in it, so a private repository needs credentials git finds on its own, such as an ssh key or a credential helper.
- **Removing** deletes the plugin's folder, or only the link to one, and keeps its data.

## The daemon

**Settings → About** shows each machine's daemon, with **Restart** and **Stop**.

- **Restart** cuts running turns short. They carry on afterwards, but background processes stop.
- **Stop** sticks: rho-ui won't start that daemon again by itself until you press **Start** or rho-ui restarts.
- **Both disconnect every other client** of that daemon, such as rho's terminal UI or another rho-ui. Before you confirm, they say how many, if the daemon runs rho 3.9 or later.
- **A daemon too old for rho-ui** refuses to connect. **Updates** offers to update rho there, or to restart the daemon into the newer rho installed there. On a remote machine, that takes rho 3.9 or later installed there when the daemon is busy: with an older rho, rho-ui can only show rho's message with **Retry**.
- **A daemon newer than rho-ui** refuses to connect too, and **Updates** says to update rho-ui.
- **A daemon of another build**, such as one built from source, speaks the same protocol, but some requests may fail. The sidebar warns until you close the warning or turn off **Warn about other builds** in About.

## Updating rho

rho-ui checks each machine for a newer rho when it connects, at most once an hour, because GitHub allows 60 unauthenticated requests an hour. **Updates**, in the sidebar and in **Settings → About**, runs `rho update` on each machine you leave checked, so rho updates itself the way it was installed. When that needs a terminal, as pacman's `sudo` does, rho-ui shows the command to copy instead. So does rho on Windows before 3.10, which only prints its update, and a Scoop, Cargo or mise install of rho there.

After an update, the daemon keeps running the old rho until nothing would be cut short, and rho-ui connects again by itself once it restarts. **Restart now** in its row doesn't wait. A rho too old for `rho update --check` gets no offer: update it once by hand.
