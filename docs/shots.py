# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow>=11"]
# ///
"""Copy the docs' screenshots from the headless UI tests' output.

`RHO_UI_SHOTS=1` enables the full gallery in `target/ui-shots/`; the docs
use the few SHOTS names, each as the WebP it names in docs/public/shots/.
Their tests draw them in rho Blue, the website's colors: a test whose shot
is added here calls `Harness::use_docs_theme`.
The README's and the Machines guide's are of a real session, recorded from
a real rho (see docs/testing.md). Run it after a UI change the docs show:

    RHO_UI_SHOTS=1 cargo test -p rho-ui ui_tests && uv run docs/shots.py

They are in DejaVu Sans and DejaVu Sans Mono. Where the tests draw in another
font, name a fonts.conf that lists only DejaVu's folder in FONTCONFIG_FILE.
"""

from pathlib import Path

from PIL import Image

# The WebP each screenshot becomes.
SHOTS = {
    "recorded-machines": "machines-listed",
    "machine-graph-2-nothing-selected": "machines-graph",
    "machine-graph-2-list": "machines-list",
    "machine-link-preview": "machines-link-preview",
    "machine-link-linked": "machines-link",
    "machine-link-unlink": "machines-unlink",
    "machine-link-asleep-asleep": "machines-asleep",
    "cross-machine-family-search": "sessions-on-mac",
    "pr-overview-board": "pr-overview",
    "pull-request-pr": "pull-request-pr",
    "recorded-session": "work-steps",
    "panel-example-starter": "panel-starter",
    "panel-example-gallery-alone": "panel-gallery",
    "panel-example-dialog-alone": "panel-dialog",
}

root = Path(__file__).resolve().parent.parent
source = root / "target" / "ui-shots"
dest = root / "docs" / "public" / "shots"
dest.mkdir(parents=True, exist_ok=True)
for shot, name in SHOTS.items():
    image = Image.open(source / f"{shot}.png").convert("RGB")
    image.thumbnail((1600, 1600))
    image.save(dest / f"{name}.webp", quality=85, method=6)
    print(f"{name}.webp {image.size[0]}x{image.size[1]}")
