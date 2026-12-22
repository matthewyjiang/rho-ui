"""The network between the browser and `rho-ui serve`, for a step to lose."""

import contextlib
import socket
import threading
from urllib.parse import urlsplit


class Network:
    """Passes on what comes to `url`, an address of its own, to the server
    at the URL it is given."""

    def __init__(self, server):
        address = urlsplit(server)
        self.server = (address.hostname, address.port)
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.url = server.replace(address.netloc, "127.0.0.1:%d" % self.listener.getsockname()[1])
        self.up = threading.Event()
        self.up.set()
        self.passing = []
        threading.Thread(target=self._listen, daemon=True).start()

    @contextlib.contextmanager
    def lost(self):
        """Nothing gets through meanwhile, and nobody is told. After, what was
        connected is gone, and only a new connection gets through."""
        self.up.clear()
        try:
            yield
        finally:
            for end in self.passing:
                hang_up(end)
            self.up.set()

    def _listen(self):
        while True:
            browser, _ = self.listener.accept()
            threading.Thread(target=self._connect, args=[browser], daemon=True).start()

    def _connect(self, browser):
        self.up.wait()
        server = socket.create_connection(self.server)
        self.passing += [browser, server]
        for ends in ((browser, server), (server, browser)):
            threading.Thread(target=self._pass_on, args=ends, daemon=True).start()

    def _pass_on(self, source, to):
        with contextlib.suppress(OSError):  # Until either end hangs up.
            while data := source.recv(1 << 16):
                self.up.wait()
                to.sendall(data)
        hang_up(to)


def hang_up(end):
    with contextlib.suppress(OSError):  # It may have already.
        end.shutdown(socket.SHUT_RDWR)
