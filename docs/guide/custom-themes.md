---
title: Custom themes
---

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
- **Fonts, sizes, radii and shadows** in a theme file are left out. Rho UI's settings choose those.
- **A file that doesn't read**, such as one saved mid-edit, keeps its themes as they were when it last read, and Appearance says why and where. A file that hasn't read since Rho UI started offers no themes, and a setting that names one of them shows Rho UI's own theme until it does. Keys Kit wouldn't use, such as a misspelt color, are listed under the file and otherwise skipped.
- **A folder made anew**, as some dotfile tools do, isn't watched any more. Restart Rho UI to see its changes.
- **Other tools can write themes there too.** With [Dux Shell](https://github.com/duxlabs-dev/dux-shell), the [rho-ui-dux](https://github.com/matthewyjiang/rho-ui-dux) plugin keeps **Dux Dark** and **Dux Light** in step with your wallpaper's palette.
- **In the browser** (`rho-ui serve`), the themes come from the folder on the server's machine, and **Import…** adds to it. Edit them there: open pages show a saved edit within seconds.
