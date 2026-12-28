"""The To do panel's program. Rho UI runs it once for each call."""

import json
import sqlite3
import sys
from pathlib import Path

call = sys.argv[-1]  # "show" or "act"
asked = json.load(sys.stdin.buffer)  # {} or {"name": ..., "args": ...}

# Calls may run at the same time. A database has them change it in turn.
db = sqlite3.connect(Path(__file__).with_name("todos.db"))
db.execute("CREATE TABLE IF NOT EXISTS todos (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT)")

if call == "act":
    args = asked["args"]
    with db:
        if asked["name"] == "add":
            db.execute("INSERT INTO todos (title) VALUES (?)", [args["title"]])
        elif asked["name"] == "done":
            db.execute("DELETE FROM todos WHERE id = ?", [args["id"]])

todos = db.execute("SELECT id, title FROM todos ORDER BY id")
print(json.dumps({"data": [{"id": id, "title": title} for id, title in todos]}))
