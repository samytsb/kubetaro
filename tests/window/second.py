"""The app a second time, over the first window, and a network that a scenario cuts.

Every scenario that needs another account, another cluster or no network at all takes them here.
"""

import contextlib
import json
import os
import pathlib
import re
import socket
import tempfile
import threading
from unittest import mock

from window import start_app


class Relay:
    """A way to a server that the scenario cuts, as a network that goes down. Both ways to do it may be
    called twice: a step brings the network where it needs it."""

    def __init__(self, host, port):
        self.server, self.ends, self.port = (host, port), set(), 0
        self.door = None
        # The one whose server is this relay, for an app that a scenario opens once more on it.
        self.kubeconfig = None
        self.open()

    def open(self):
        """The way is there, or there again: on the port it had, the one the app knows."""
        if self.door is None or self.door.fileno() < 0:
            self.door = socket.create_server(("127.0.0.1", self.port))
            self.port = self.door.getsockname()[1]
            threading.Thread(target=self._serve, args=[self.door], daemon=True).start()

    def cut(self):
        """What is open ends, and nobody answers on the port any more."""
        door, self.door = self.door, None
        if door is not None:
            # `shutdown` wakes the thread that waits on it, `close` does not.
            self._end(door)
            door.close()
        for end in list(self.ends):
            self._end(end)

    @staticmethod
    def _end(one):
        with contextlib.suppress(OSError):
            one.shutdown(socket.SHUT_RDWR)

    def _serve(self, door):
        with contextlib.suppress(OSError):
            while True:
                here, _ = door.accept()
                threading.Thread(target=self._carry, args=(door, here), daemon=True).start()

    def _carry(self, door, here):
        with contextlib.suppress(OSError), here, socket.create_connection(self.server) as there:
            ends = {here, there}
            self.ends |= ends
            # A cut that came before this line did not see these two.
            if door.fileno() >= 0:
                back = threading.Thread(target=self._pass, args=(there, here), daemon=True)
                back.start()
                self._pass(here, there)
                back.join()
            self.ends -= ends

    def _pass(self, source, target):
        with contextlib.suppress(OSError):
            while data := source.recv(65536):
                target.sendall(data)
        self._end(target)


@contextlib.contextmanager
def second_app(window, name, title, kubeconfig, context=None, *, says="Connecté", home=None, more=None,
               bounds="0,0,1440,900"):
    """The app once more, over `window`. Its opening is the step `title`, passed once its foot says `says`.

    One data folder has one app: this one has its own, `home` for a scenario that fills it or keeps it.
    `more`: variables of its environment. What it prints goes to `<out>/<name>/app.txt`, its steps and its
    pictures to the report of `window`. When it does not open, each of its steps fails at once.
    """
    own = tempfile.TemporaryDirectory(ignore_cleanup_errors=True) if home is None else contextlib.nullcontext(home)
    with own as folder:
        told = {f"XDG_{what}_HOME": str(pathlib.Path(folder, what.lower()))
                for what in ("CONFIG", "DATA", "STATE", "CACHE")}
        with mock.patch.dict(os.environ, told | (more or {})):
            other = start_app(window.app.args[0], window.out / name, "--kubeconfig", str(kubeconfig),
                              *(("--context", context) if context else ()),
                              "--lang", "fr", "--window-bounds", bounds)
        other.out, other.steps = window.out, window.steps
        with other:
            with other.step(title):
                other.ready()
                other.wait_for(lambda: f"the foot does not say {says!r}",
                               lambda: says in other.said(sidebar=True), timeout=60)
            _, problem, _, _ = other.steps[-1]
            if problem:
                other.close()
            yield other


def connected_again(second, relay):
    """The network is there, or there again, and the window says so. Nobody touches the app: it tries again
    every 30 s at most."""
    relay.open()
    second.wait_for("it does not say that it is connected", lambda: second.find("Connecté", whole=False)
                    and "live" in second.said(), timeout=90)


def opened_offline(window, cluster, page):
    """The page `page`, that an app without a network opens for the first time: it holds nothing of it, and
    says why."""
    with app_behind_relay(window, cluster, "offline", "open the app on a network that goes down") as (second, relay):
        with second.step(f"without a network, a page that nobody read says that the server is away: {page}"):
            # Its entry comes once the app knows what the cluster serves. The page reads after that, and
            # after the list of the Pods.
            second.entry(page, timeout=60)
            second.go("Pods")
            connected_again(second, relay)
            relay.cut()
            second.see("Hors ligne · cache local", timeout=90)
            second.go(page)
            second.see("Serveur injoignable.", "Essayé à ", timeout=60)
            said = second.said()
            assert not re.search(r"\b0 règle", said), f"it counts rules that nobody read: {said}"
            assert "Lu à " not in said, f"it read nothing, and says when it did: {said}"
            second.shot(f"{page} without a network")


@contextlib.contextmanager
def app_behind_relay(window, cluster, name, title, token=None, more=None, home=None):
    """`second_app` on the same cluster, and the relay that is its network. `token`: the one of a
    ServiceAccount, for another user than the first window. `more`, `home`: as for `second_app`."""
    config = json.loads(cluster.kubectl("config", "view", "--raw", "--minify", "-o", "json"))
    server = config["clusters"][0]["cluster"]
    host, port = re.fullmatch(r"https://([^:/]+):(\d+)/?", server["server"]).groups()
    if token:
        config["users"][0]["user"] = {"token": token}
    relay = Relay(host, int(port))
    server["server"] = f"https://127.0.0.1:{relay.port}"
    try:
        # The file holds the keys of the cluster: it goes away with the window.
        with tempfile.TemporaryDirectory() as folder:
            relay.kubeconfig = pathlib.Path(folder, "config.json")
            relay.kubeconfig.write_text(json.dumps(config))
            with second_app(window, name, title, relay.kubeconfig, cluster.context, more=more, home=home) as second:
                yield second, relay
    finally:
        relay.cut()
