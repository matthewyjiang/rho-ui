"""Fails if the desktop app draws a control the page of `rho-ui serve` lacks,
or has disabled, in a view of views.json: compare_views.py DESKTOP PAGE..., the
folders the two halves write, the page's one for each job (docs/testing.md)."""

import json
import re
import sys
from collections import Counter
from pathlib import Path

# Not controls: where the desktop says "This machine" of the computer it runs
# on, which a page's machine needn't be, and the folder of the title bar's
# project, as each half has its own.
WORDS = {
    "machine-node-state-local",
    "project-card-#-place",
    "Add MCP server on this machine",
    "Add trigger on this machine",
    "Add panel on this machine",
}


def control(id, label):
    """What to know a control by on both sides: numbers differ from run to
    run, as does the age a session's row says, since the page's walks take
    longer, and an id that is only a place says nothing without its label."""
    label = re.sub(r", (now|\d+[mhdwy])(?=,|$)", ", age", label)  # time.rs, relative_age
    id, label = (re.sub(r"\d+", "#", text) for text in (id, label))
    if "/" in id or not re.search(r"[a-z]", id):
        id = ""
    return (id, label) if id or label else None


def controls(folders, view):
    """How many of each control the view has enabled, and disabled."""
    written = [file for folder in folders if (file := folder / f"{view}.json").exists()]
    assert written, f"{view} is in none of {', '.join(map(str, folders))}"
    drawn = json.loads(written[0].read_text())
    enabled, disabled = Counter(), Counter()
    for c in drawn:
        if name := control(c["id"], c["label"]):
            (disabled if c["disabled"] else enabled)[name] += 1
    return enabled, disabled


def main(desktop, *pages):
    problems = []
    left_out = set(json.loads((desktop / "left-out.json").read_text()))  # web_gaps.rs
    for view in json.loads(Path(__file__).with_name("views.json").read_text()):
        wanted, resting = controls([desktop], view)
        enabled, disabled = controls(pages, view)
        # One the desktop has disabled, as an empty composer's Send, has to be there too.
        missing = (wanted + resting - enabled - disabled) | (wanted - enabled)
        for name in sorted(missing):
            id, label = name
            if not {id, label} & (left_out | WORDS):
                problems.append(
                    f'{view}: "{label or id}" ({id or "no id"}): the desktop app has {wanted[name]} '
                    f"and {resting[name]} disabled, the page {enabled[name]} and {disabled[name]} disabled. "
                    "Make it work in the page, or add it to LEFT_OUT in crates/rho-ui/src/web_gaps.rs"
                )
        for id, label in enabled + disabled:
            if {id, label} & left_out:
                problems.append(f'{view}: the page has "{label or id}", so take it out of LEFT_OUT in web_gaps.rs')
    print("\n".join(problems) or "the page has every control the desktop app has")
    return bool(problems)


if __name__ == "__main__":
    sys.exit(main(*map(Path, sys.argv[1:])))
