"""The gallery's program: a few made-up builds, which it really changes.

Rho UI runs it once for each call, with what it is asked for as the last
argument and one line of JSON on stdin. The answer goes to stdout.
"""

import json
import sys
import time
from pathlib import Path

FILE = Path(__file__).with_name("gallery.json")

START = {
    "settings": {"name": "nightly", "notes": "", "branch": "main", "deploy": True},
    "next": 5,
    "builds": [
        {"id": 4, "title": "Fix the login page", "state": "failed", "took": "48 s"},
        {"id": 3, "title": "Teach the parser about tabs", "state": "passed", "took": "2 min"},
        {"id": 2, "title": "Update the icons", "state": "passed", "took": "1 min"},
        {"id": 1, "title": "First light", "state": "waiting", "took": ""},
    ],
}


def act(state, name, args):
    """Changes `state`, or raises a `ValueError` for the person to read."""
    builds = state["builds"]
    if name == "run":
        for build in builds:
            if build["id"] == args["id"]:
                build.update(state="passed", took="2 s")
    elif name == "note":
        for build in builds:
            if build["id"] == args["id"]:
                build["note"] = args["text"]
    elif name == "publish":
        raise ValueError("The registry didn't take the build: it wants a version number.")
    elif name == "delete":
        state["builds"] = [build for build in builds if build["id"] != args["id"]]
    elif name == "add":
        if any(build["title"] == args["title"] for build in builds):
            raise ValueError(f"There is a build called “{args['title']}” already.")
        builds.insert(0, {"id": state["next"], "title": args["title"], "state": "waiting", "took": ""})
        state["next"] += 1
    elif name == "save":
        state["settings"] = args
    else:
        raise ValueError(f"This panel can't {name}.")


verb, asked = sys.argv[-1], json.load(sys.stdin.buffer)
if verb == "act":
    # The work. Another call may change the builds meanwhile, so they are read after it.
    time.sleep(2 if asked["name"] == "run" else 1)
state = json.loads(FILE.read_text(encoding="utf-8")) if FILE.exists() else START
try:
    if verb == "act":
        act(state, asked["name"], asked["args"])
        # In one step, for a call that reads it now.
        new = FILE.with_suffix(".new")
        new.write_text(json.dumps(state), encoding="utf-8")
        new.replace(FILE)
    answer = {"data": state}
except ValueError as error:
    answer = {"error": str(error)}
print(json.dumps(answer))
