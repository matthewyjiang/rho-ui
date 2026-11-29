# Themes from GPUI Kit

These theme files are copied unmodified from GPUI Kit's `themes/` folder,
https://github.com/longbridge/gpui-kit/tree/1c59d661e04f95ffa6afa7f751675118689bec63/themes,
under the Apache License 2.0 (`LICENSE-APACHE`, from the same commit, Copyright
2024 - 2026 Longbridge). Each is Kit's port of another project's color scheme,
under that project's license:

| File | Theme | Upstream | License | Copyright |
| --- | --- | --- | --- | --- |
| `ayu.json` | Ayu | https://github.com/ayu-theme/ayu-colors, by way of Zed's port, https://github.com/zed-industries/zed/tree/main/assets/themes/ayu | MIT | Copyright (c) 2016 Ike Ku |
| `catppuccin.json` | Catppuccin | https://github.com/catppuccin/catppuccin | MIT | Copyright (c) 2021 Catppuccin |
| `everforest.json` | Everforest | https://github.com/sainnhe/everforest | MIT | Copyright (c) 2019 sainnhe |
| `flexoki.json` | Flexoki | https://github.com/kepano/flexoki | MIT | Copyright (c) 2023 Steph Ango |
| `gruvbox.json` | Gruvbox | https://github.com/morhetz/gruvbox | MIT/X11, per its README | none given; author Pavel Pertsev (morhetz) |
| `solarized.json` | Solarized | https://github.com/altercation/solarized | MIT | Copyright (c) 2011 Ethan Schoonover |
| `spaceduck.json` | Spaceduck | https://github.com/pineapplegiant/spaceduck | MIT | Copyright (c) 2020 pineapplegiant |
| `tokyonight.json` | Tokyo Night | https://github.com/folke/tokyonight.nvim | Apache-2.0 | none given; author Folke Lemaitre |

The MIT notices, verbatim, are in `LICENSE-THIRD-PARTY`; the Apache License's
text is `LICENSE-APACHE`.

rho-ui ships only the themes listed in `themes::BUNDLED`: those whose syntax
colors are their own. Several of Kit's dark themes carry the same placeholder
syntax colors (keyword `#E19773`), so they're left out.
