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


def compare(base, head):
    """GitHub's comparison of two commits of Rho."""
    url = f"https://api.github.com/repos/matthewyjiang/rho/compare/{base}...{head}?per_page=1"
    # Runners share their addresses, and so the limit on anonymous requests.
    token = os.getenv("GITHUB_TOKEN")
    headers = {"Authorization": f"Bearer {token}"} if token else {}
    try:
        with urlopen(Request(url, headers=headers)) as response:
            return json.load(response)
    except OSError as error:
        raise SystemExit(f"Could not compare {base} with Rho's {head}: {error}")


def check(name, dependencies, key, packages, release, beta=None):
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
        if release and not beta:
            raise SystemExit(f"Replace the {name} pin with a crates.io version before release")
        rev = dep.get("rev", "")
        if dep.get("git") != RHO or not re.fullmatch("[0-9a-f]{40}", rev):
            raise SystemExit(f"Pin {name} to a full commit rev from {RHO}")
        if locked.get("source") != f"git+{RHO}?rev={rev}#{rev}":
            raise SystemExit(f"Update Cargo.lock to match {name} at {rev}")
        if compare(rev, "main")["merge_base_commit"]["sha"] != rev:
            raise SystemExit(f"{name} at {rev} is not merged into {RHO}'s main")
        # A beta of Rho publishes no crates. Its tag is main plus the commit
        # that names the version.
        if release and compare(rev, beta)["ahead_by"] != 1:
            raise SystemExit(f"Pin {name} to the commit of main that {beta} was made from")
    elif not dep.get("version") or locked.get("source") != CRATES_IO:
        raise SystemExit(f"Use {name} from crates.io and update Cargo.lock")
    return locked["version"]


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--release", action="store_true", help="require crates.io for both crates")
release = parser.parse_args().release or version_changed()
packages = read("Cargo.lock")["package"]
workspace = read("Cargo.toml")["workspace"]["dependencies"]
core = read("crates/rho-ui-core/Cargo.toml")["dependencies"]
needs = Path("needs-rho").read_text().strip()
if not re.fullmatch(r"(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}(-beta\.[1-9]\d*)?", needs):
    raise SystemExit(f"needs-rho must name a Rho release, not {needs!r}")
tag = f"rho-coding-agent-v{needs}"
beta = tag if "-beta." in needs else None
if release and beta and "-beta." not in read("crates/rho-ui/Cargo.toml")["package"]["version"]:
    raise SystemExit(f"Only a beta of rho-ui can need Rho {needs}")
protocol = check("rho-protocol", workspace, "rho-protocol", packages, release, beta)
check("rho-a2ui", core, "a2ui", packages, release)

# The two version lines don't move together, so the release itself says which
# protocol it has. Before one, the protocol built against may not be out yet.
if release:
    url = f"https://raw.githubusercontent.com/matthewyjiang/rho/{tag}/crates/rho-protocol/Cargo.toml"
    try:
        with urlopen(url) as response:
            released = tomllib.loads(response.read().decode())["package"]["version"]
    except OSError as error:
        raise SystemExit(f"Could not read the rho-protocol of Rho {needs}: {error}")
    if released != protocol:
        raise SystemExit(f"Rho {needs} in needs-rho has rho-protocol {released}, but rho-ui is built with {protocol}")
