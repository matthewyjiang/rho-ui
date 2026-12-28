"""The To do panel's program. Rho UI runs it once for each call."""

import json
import sys
import uuid
from pathlib import Path

FILE = Path(__file__).with_name("todos.json")
todos = json.loads(FILE.read_text()) if FILE.exists() else []

call = sys.argv[-1]  # "show" or "act"
asked = json.load(sys.stdin.buffer)  # {} or {"name": ..., "args": ...}

if call == "act":
    args = asked["args"]
    if asked["name"] == "add":
        todos.append({"id": uuid.uuid4().hex, "title": args["title"]})
    elif asked["name"] == "done":
        todos = [todo for todo in todos if todo["id"] != args["id"]]
    FILE.write_text(json.dumps(todos))

print(json.dumps({"data": todos}))
