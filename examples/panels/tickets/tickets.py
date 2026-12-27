"""An example panel's program: a list of tickets, each with a note.

Rho UI runs it once for each call, with what it is asked for as the last
argument and one line of JSON on stdin. The answer goes to stdout.
"""

import json
import sys
from pathlib import Path

FILE = Path(__file__).with_name("tickets.json")

tickets = [
    {"id": "T-1", "title": "The printer is on fire", "note": ""},
    {"id": "T-2", "title": "Coffee machine asks for a password", "note": ""},
]
if FILE.exists():
    tickets = json.loads(FILE.read_text(encoding="utf-8"))

verb, asked = sys.argv[-1], json.load(sys.stdin.buffer)
answer = {"data": {"tickets": tickets}}
if verb == "act" and asked["name"] == "reply":
    if asked["args"]["text"] == "fail":
        answer = {"error": "The ticket system didn't take the reply."}
    else:
        for ticket in tickets:
            if ticket["id"] == asked["args"]["id"]:
                ticket["note"] = asked["args"]["text"]
        FILE.write_text(json.dumps(tickets), encoding="utf-8")
elif verb != "show":
    answer = {"error": f"This panel can't {verb}."}
print(json.dumps(answer))
