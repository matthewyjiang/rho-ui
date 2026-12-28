"""Writes theme.json, NSH's theme, from rho-ui's own theme file, so both apps
draw with the same colors: `python3 theme.py`."""
import json
from pathlib import Path

# NSH's token, and the rho-ui color it is. The last six are rho's own.
TOKENS = {
    "background": "background", "foreground": "foreground",
    "card": "group_box.background", "card-foreground": "group_box.foreground",
    "popover": "popover.background", "popover-foreground": "popover.foreground",
    "primary": "primary.background", "primary-foreground": "primary.foreground",
    "secondary": "secondary.background", "secondary-foreground": "secondary.foreground",
    "muted": "muted.background", "muted-foreground": "muted.foreground",
    "accent": "accent.background", "accent-foreground": "accent.foreground",
    "destructive": "danger.background", "border": "border",
    "input": "input.border", "ring": "ring",
    "link": "link", "thought": "base.magenta", "added": "success.background",
    "removed": "danger.background", "chrome": "title_bar.background",
    "selection": "selection.background",
}
source = Path(__file__).resolve().parents[1] / "crates/rho-ui/themes/rho-ui.json"
themes = {t["mode"]: t["colors"] for t in json.loads(source.read_text())["themes"]
          if t["name"] in ("rho Light", "rho Dark")}
css = {mode: {name: themes[mode][key] for name, key in TOKENS.items()} for mode in ("light", "dark")}
css["theme"] = {"radius": "6px"}
Path(__file__).with_name("theme.json").write_text(json.dumps({"cssVars": css}, indent=2) + "\n")
