"""Framing, message authentication and the append-only journal for the S03 prototype."""

import hashlib
import hmac
import json
import os
import socket
import struct
import subprocess
import time
from pathlib import Path

VERSION = 1
MAX_FRAME = 65536
MAX_JOURNAL_BYTES = 4 * 1024 * 1024


class FrameError(Exception):
    pass


class JournalError(Exception):
    pass


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def mac(key, value):
    return hmac.new(key, canonical(value), hashlib.sha256).hexdigest()


def seal(key, message):
    return {**message, "v": VERSION, "mac": mac(key, {**message, "v": VERSION})}


def verify(key, message):
    if not isinstance(message, dict) or not isinstance(message.get("mac"), str):
        return False
    body = {k: v for k, v in message.items() if k != "mac"}
    return body.get("v") == VERSION and hmac.compare_digest(message["mac"], mac(key, body))


def send(sock, value, fds=()):
    data = canonical(value)
    if len(data) > MAX_FRAME:
        raise FrameError("oversized")
    header = struct.pack(">I", len(data))
    if fds:
        socket.send_fds(sock, [header], list(fds))
        sock.sendall(data)
    else:
        sock.sendall(header + data)


def recv_exact(sock, size):
    chunks, remaining = [], size
    while remaining:
        chunk = sock.recv(remaining)
        if not chunk:
            raise FrameError("truncated")
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def recv(sock):
    (size,) = struct.unpack(">I", recv_exact(sock, 4))
    if size > MAX_FRAME:
        raise FrameError("oversized")
    try:
        value = json.loads(recv_exact(sock, size))
    except (ValueError, UnicodeDecodeError) as exc:
        raise FrameError("malformed") from exc
    if not isinstance(value, dict):
        raise FrameError("malformed")
    return value


def request(path, key, message, timeout=10.0, fds=()):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(timeout)
        sock.connect(str(path))
        send(sock, seal(key, message), fds)
        reply = recv(sock)
    if not verify(key, reply):
        raise FrameError("unauthenticated reply")
    return reply


def continuous():
    return time.clock_gettime(time.CLOCK_MONOTONIC)


def boot_id():
    return subprocess.check_output(["/usr/sbin/sysctl", "-n", "kern.bootsessionuuid"], text=True).strip()


def fault(home, point):
    marker = Path(home) / "faults" / point
    if marker.exists():
        marker.unlink()
        os.kill(os.getpid(), 9)
        while True:
            time.sleep(1)


def atomic_json(path, value):
    path = Path(path)
    tmp = path.with_name(path.name + ".tmp")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        os.write(fd, canonical(value))
        os.fsync(fd)
    finally:
        os.close(fd)
    os.replace(tmp, path)
    dir_fd = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(dir_fd)
    finally:
        os.close(dir_fd)


class Journal:
    def __init__(self, path, key):
        self.path, self.key = Path(path), key
        self.records, self.errors = self.load()
        self.last = self.records[-1]["mac"] if self.records else ""
        self.seq = self.records[-1]["r"]["seq"] if self.records else 0

    def load(self):
        if not self.path.exists():
            return [], []
        records, errors, prev = [], [], ""
        data = self.path.read_bytes()
        lines = data.split(b"\n")
        for index, line in enumerate(lines):
            if not line:
                continue
            try:
                entry = json.loads(line)
                body = entry["r"]
                ok = (hmac.compare_digest(entry["mac"], mac(self.key, body)) and body.get("prev") == prev and
                      body.get("seq") == len(records) + 1)
            except (ValueError, KeyError, TypeError):
                ok = False
            if not ok:
                torn = index == len(lines) - 1 and not data.endswith(b"\n")
                errors.append({"line": index + 1, "reason": "torn-tail" if torn else "unverifiable"})
                break
            records.append(entry)
            prev = entry["mac"]
        return records, errors

    def quarantine(self):
        target = self.path.with_name(f"{self.path.name}.corrupt-{int(time.time() * 1000)}")
        os.replace(self.path, target)
        fd = os.open(self.path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        try:
            for entry in self.records:
                os.write(fd, canonical(entry) + b"\n")
            os.fsync(fd)
        finally:
            os.close(fd)
        return str(target)

    def append(self, kind, **fields):
        body = {"kind": kind, "seq": self.seq + 1, "prev": self.last, "wall": time.time(),
                "continuous": continuous(), **fields}
        entry = {"r": body, "mac": mac(self.key, body)}
        data = canonical(entry) + b"\n"
        try:
            size = self.path.stat().st_size if self.path.exists() else 0
            if size + len(data) > MAX_JOURNAL_BYTES:
                raise JournalError("journal bound")
            fd = os.open(self.path, os.O_WRONLY | os.O_CREAT, 0o600)
            try:
                os.lseek(fd, 0, os.SEEK_END)
                if os.write(fd, data) != len(data):
                    raise JournalError("short write")
                os.fsync(fd)
            finally:
                os.close(fd)
        except OSError as exc:
            raise JournalError(str(exc)) from exc
        self.records.append(entry)
        self.last, self.seq = entry["mac"], body["seq"]
        return body
