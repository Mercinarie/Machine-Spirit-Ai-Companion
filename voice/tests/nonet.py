"""Blocks every socket in this Python process and records each attempt."""

import socket

attempts: list[str] = []


class NetworkBlocked(OSError):
    pass


def _deny(what):
    def deny(*args, **kwargs):
        attempts.append(f"{what}{args[1:] if args else ''}")
        raise NetworkBlocked(f"network use blocked in tests: {what}")

    return deny


def install() -> None:
    socket.socket.connect = _deny("connect")
    socket.socket.connect_ex = _deny("connect_ex")
    socket.socket.sendto = _deny("sendto")
    socket.socket.bind = _deny("bind")
    socket.create_connection = _deny("create_connection")
    socket.getaddrinfo = _deny("getaddrinfo")
    socket.gethostbyname = _deny("gethostbyname")
