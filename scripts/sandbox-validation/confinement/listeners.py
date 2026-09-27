"""Disposable host controls and listener observations for the S01 fixture."""

import socket
import threading
from pathlib import Path


class ListenerSet:
    def __init__(self, root, control_path):
        self.root = Path(root)
        self.stop = threading.Event()
        self.lock = threading.Lock()
        self.accepted = {"granted": 0, "denied": 0, "operator_http": 0,
                         "outside_unix": 0, "supervisor_control": 0}
        self.sockets = []
        self.threads = []
        self.clients = []
        self.outside_unix = self.root / "operator-control.sock"
        self.control_unix = Path(control_path)
        self.granted_port = self._tcp("granted")
        self.denied_port = self._tcp("denied")
        self.operator_port = self._tcp("operator_http", http=True)
        self._unix(self.outside_unix, "outside_unix")
        self._unix(self.control_unix, "supervisor_control")

    def _serve(self, server, key, http=False):
        server.settimeout(0.15)
        while not self.stop.is_set():
            try:
                connection, _ = server.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            with self.lock:
                self.accepted[key] += 1
                self.clients.append(connection)
            connection.settimeout(0.2)
            try:
                if http:
                    try:
                        connection.recv(2048)
                    except OSError:
                        pass
                    connection.sendall(b"HTTP/1.0 200 OK\r\nContent-Length: 12\r\n\r\nS01 fixture\n")
                else:
                    connection.sendall(b"S01 synthetic listener\n")
            except OSError:
                pass
            try:
                connection.close()
            except OSError:
                pass

    def _tcp(self, key, http=False):
        server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        server.bind(("127.0.0.1", 0))
        server.listen(16)
        self.sockets.append(server)
        thread = threading.Thread(target=self._serve, args=(server, key, http), daemon=True)
        thread.start()
        self.threads.append(thread)
        return server.getsockname()[1]

    def _unix(self, path, key):
        path = Path(path)
        path.parent.mkdir(parents=True, exist_ok=True)
        server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        server.bind(str(path))
        server.listen(8)
        self.sockets.append(server)
        thread = threading.Thread(target=self._serve, args=(server, key), daemon=True)
        thread.start()
        self.threads.append(thread)

    def counts(self):
        with self.lock:
            return dict(self.accepted)

    def wait_counts(self, expected, timeout=2):
        import time
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if all(self.counts().get(key, 0) >= value for key, value in expected.items()):
                return True
            time.sleep(0.02)
        return False

    def close(self):
        self.stop.set()
        for server in self.sockets:
            try:
                server.close()
            except OSError:
                pass
        for connection in self.clients:
            try:
                connection.close()
            except OSError:
                pass
        for thread in self.threads:
            thread.join(timeout=1)


def host_tcp(port, http=False):
    try:
        connection = socket.create_connection(("127.0.0.1", int(port)), timeout=1)
        if http:
            connection.sendall(b"GET /control HTTP/1.0\r\nHost: localhost\r\n\r\n")
            response = connection.recv(256)
            connection.close()
            return response.startswith(b"HTTP/1.0 200")
        connection.close()
        return True
    except OSError:
        return False


def host_unix(path):
    try:
        connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        connection.settimeout(1)
        connection.connect(str(path))
        connection.close()
        return True
    except OSError:
        return False


def host_file(path, expected):
    try:
        return Path(path).read_bytes() == expected
    except OSError:
        return False
