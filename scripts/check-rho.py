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
        # Runners share their addresses, and so the limit on anonymous requests.
        token = os.getenv("GITHUB_TOKEN")
        headers = {"Authorization": f"Bearer {token}"} if token else {}
        try:
            with urlopen(Request(url, headers=headers)) as response:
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

# The two version lines don't move together, so the release itself says which
# protocol it has. Before one, the protocol built against may not be out yet.
needs = Path("needs-rho").read_text().strip()
if not re.fullmatch(r"(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}", needs):
    raise SystemExit(f"needs-rho must name a Rho release, not {needs!r}")
if release:
    url = f"https://raw.githubusercontent.com/matthewyjiang/rho/rho-coding-agent-v{needs}/crates/rho-protocol/Cargo.toml"
    try:
        with urlopen(url) as response:
            released = tomllib.loads(response.read().decode())["package"]["version"]
    except OSError as error:
        raise SystemExit(f"Could not read the rho-protocol of Rho {needs}: {error}")
    if released != protocol:
        raise SystemExit(f"Rho {needs} in needs-rho has rho-protocol {released}, but rho-ui is built with {protocol}")
