"""A machine of the test's own: a home, a fake daemon, and `rho-ui serve` in
front of it, as the page's user has."""

import contextlib
import functools
import json
import os
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


@functools.cache
def built():
    """The folder of CI's profile, wherever cargo builds."""
    command = ["cargo", "metadata", "--no-deps", "--format-version=1", "--locked"]
    said = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, check=True).stdout
    return Path(json.loads(said)["target_directory"]) / "ci"


class Daemon:
    """The fake daemon, `daemon.rs`. Any method asks it what it got,
    `daemon.prompts("tally")`, or has it do something."""

    def __init__(self, program: Path, folder: Path, env: dict, log):
        self.process = subprocess.Popen(
            [program, folder],
            env=env, cwd=folder, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log,
        )
        self.socket = self._answer()

    def _answer(self):
        line = self.process.stdout.readline()
        assert line, "the fake daemon stopped: see daemon.txt"
        return json.loads(line)

    def __getattr__(self, question):
        def ask(*words):
            print(question, *words, file=self.process.stdin, flush=True)
            return self._answer()

        return ask


class Machine:
    """`folder` is where the session "tally" works: a git repository with a
    file changed since its commit."""

    def __init__(self, root: Path, logs: Path):
        self.daemon = self.server = None
        self.logs = [open(logs / name, "w") for name in ("daemon.txt", "server.txt")]
        try:
            self._start(root)
        except BaseException:
            self.stop()
            raise

    def _start(self, root):
        self.home = root / "home"
        self.folder = self.home / "tally"
        self.folder.mkdir(parents=True)
        # Nothing of this machine's user: not their PATH, whose `rho` would
        # start a real daemon, nor their Rho home, which the shells Rho
        # opens name in RHO_HOME.
        self.env = {"HOME": str(self.home), "PATH": "/usr/bin:/bin", "SHELL": "/bin/sh"}
        self.daemon = Daemon(built() / "examples/browser-test-daemon", self.folder, self.env, self.logs[0])
        # Where the server looks for a `rho` that isn't on PATH.
        self.rho = self.home / ".local/bin/rho"
        self.rho.parent.mkdir(parents=True)
        self.answer_as_rho()
        self.server = subprocess.Popen(
            [built() / "rho-ui", "serve", "--port", "0", "--web", ROOT / "target/web-test"],
            env=self.env, cwd=self.home, text=True, stderr=subprocess.PIPE,
        )
        line = self.server.stderr.readline()
        self.logs[1].write(line)
        assert "open http://" in line, f"rho-ui serve said {line!r}, not where it listens"
        self.url = line.split("open ", 1)[1].strip()

    def answer_as_rho(self, latest=None):
        """Gives the machine a `rho` that finds version `latest` out. Without
        one it can't check, so no view says that a check failed: the
        desktop's half of `views.json` has no `rho` to ask."""
        status = {"pid": 7, "socket": self.daemon.socket}
        check = {"current": "9.9.9", "latest": latest, "update_available": True, "needs_terminal": False}
        new = self.rho.with_suffix(".new")
        new.write_text(f"""#!/bin/sh
echo "$*" >> "$HOME/rho-runs"
case "$*" in
  'daemon status --json') [ ! -e "$HOME/daemon-lost" ] && echo '{json.dumps(status)}' ;;
  --version) echo 'rho 9.9.9' ;;
  update*) {f"echo '{json.dumps(check)}'" if latest else "exit 2"} ;;
esac
""")
        new.chmod(0o755)
        # The server may be starting the old one, which can't be written to then.
        os.replace(new, self.rho)

    def add_panel(self):
        """Gives the machine's user the example panel, "tickets"."""
        panel = self.home / ".config/rho-ui/panels/tickets"
        shutil.copytree(ROOT / "examples/panels/tickets", panel)

    def _runs(self, command):
        return (self.home / "rho-runs").read_text().splitlines().count(command)

    def starts(self):
        """How many times the daemon was to be started, once a connect."""
        return self._runs("daemon start --json")

    @contextlib.contextmanager
    def daemon_lost(self):
        """Nobody new finds the daemon meanwhile, as while it restarts. Gives
        how many times it was asked for."""
        def asked():
            return self._runs("daemon status --json")

        before, mark = asked(), self.home / "daemon-lost"
        mark.touch()
        try:
            yield lambda: asked() - before
        finally:
            mark.unlink()

    def stop(self):
        if self.server:
            self.server.terminate()
            self.logs[1].write(self.server.communicate()[1])
        if self.daemon:
            self.daemon.process.communicate()
        for log in self.logs:
            log.close()
