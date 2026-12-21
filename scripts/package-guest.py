"""Package the /guest files from cargo xtask dist-web, not the whole build tree."""

from pathlib import Path
from zipfile import ZIP_STORED, ZipFile, ZipInfo

files = ["index.html", "rho-ui.js", "rho-ui_bg.wasm"]
for family in ("NotoSans", "JetBrainsMonoNerdFont"):
    for style in ("Regular", "Bold", "Italic", "BoldItalic"):
        files.append(f"fonts/{family}-{style}.ttf")

root = Path("target/web-gz")
with ZipFile("target/rho-ui-guest-v1.zip", "w") as pack:
    for name in files:
        source = root / name
        if not source.is_file() or source.resolve() != source.absolute():
            raise ValueError(f"expected a regular file without symlinks: {source}")
        entry = ZipInfo(f"guest-v1/{name}")
        entry.create_system = 0  # DOS, without Unix ownership or permissions.
        entry.external_attr = 0x20  # Regular archive file.
        pack.writestr(entry, source.read_bytes(), compress_type=ZIP_STORED)
