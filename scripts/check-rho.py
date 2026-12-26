"""Check the two Rho sources and needs-rho. Cargo --locked checks resolution."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib
from urllib.request import Request, urlopen

RHO = "https://github.com/matthewyjiang/rho"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def read(path):
    return tomllib.loads(Path(path).read_text())


def version_changed():
    if os.getenv("GITHUB_EVENT_NAME") != "pull_request":
        return False
    manifest = "crates/rho-ui/Cargo.toml"
    base = subprocess.check_output(["git", "show", f"HEAD^1:{manifest}"], text=True)
    return tomllib.loads(base)["package"]["version"] != read(manifest)["package"]["version"]


def check(name, dependencies, key, packages, release):
    dep = dependencies.get(key, {})
    matches = [p for p in packages if p["name"] == name]
    if len(matches) != 1:
        raise SystemExit(f"Expected one {name} in Cargo.lock, found {len(matches)}")
    locked = matches[0]
    if isinstance(dep, str):
        dep = {"version": dep}
    if dep.get("package", key) != name:
        raise SystemExit(f"Declare {key} as a dependency on {name}")
    if dep.keys() & {"path", "branch", "tag", "registry", "registry-index"}:
        raise SystemExit(f"Use {name} from crates.io or a full rev from {RHO}")
    if dep.keys() & {"git", "rev"}:
        if release:
            raise SystemExit(f"Replace the {name} pin with a crates.io version before release")
        rev = dep.get("rev", "")
        if dep.get("git") != RHO or not re.fullmatch("[0-9a-f]{40}", rev):
            raise SystemExit(f"Pin {name} to a full commit rev from {RHO}")
        if locked.get("source") != f"git+{RHO}?rev={rev}#{rev}":
            raise SystemExit(f"Update Cargo.lock to match {name} at {rev}")
        url = f"https://api.github.com/repos/matthewyjiang/rho/compare/{rev}...main?per_page=1"
        request = Request(url)
        token = os.getenv("GITHUB_TOKEN", "").strip()
        # A developer's own token may have expired, which GitHub refuses.
        if token and os.getenv("GITHUB_ACTIONS") == "true":
            # urllib would send a normal header on to wherever a redirect leads.
            request.add_unredirected_header("Authorization", f"Bearer {token}")
        try:
            with urlopen(request) as response:
                ancestor = json.load(response)["merge_base_commit"]["sha"]
        except OSError as error:
            raise SystemExit(f"Could not verify {name} at {rev} against Rho main: {error}")
        if ancestor != rev:
            raise SystemExit(f"{name} at {rev} is not merged into {RHO}'s main")
    elif not dep.get("version") or locked.get("source") != CRATES_IO:
        raise SystemExit(f"Use {name} from crates.io and update Cargo.lock")
    return locked["version"]


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--release", action="store_true", help="require crates.io for both crates")
release = parser.parse_args().release or version_changed()
packages = read("Cargo.lock")["package"]
workspace = read("Cargo.toml")["workspace"]["dependencies"]
core = read("crates/rho-ui-core/Cargo.toml")["dependencies"]
protocol = check("rho-protocol", workspace, "rho-protocol", packages, release)
check("rho-a2ui", core, "a2ui", packages, release)

major, minor, _ = protocol.split(".", 2)
expected = f"{int(major) + 2}.{minor}"
if not re.fullmatch(re.escape(expected) + r"\.(0|[1-9][0-9]*)", Path("needs-rho").read_text().strip()):
    raise SystemExit(f"Set needs-rho to {expected}.x for rho-protocol {protocol}")
