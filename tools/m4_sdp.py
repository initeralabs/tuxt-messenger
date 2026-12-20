# SPDX-License-Identifier: MPL-2.0
"""Passive, single-peer SDP evidence. No packet output, storage or transmission."""
import struct

MNS, MAP, BROWSE = 0x1133, 0x1134, 0x1002
BASE = bytes.fromhex("00001000800000805f9b34fb")


def require(ok):
    if not ok:
        raise ValueError


def number(data):
    return int.from_bytes(data, "big")


def element(data):
    require(data)
    kind, size = divmod(data[0], 8)
    pos = 1
    if size < 5:
        length = 0 if kind == 0 else 1 << size
    else:
        width = 1 << (size - 5)
        pos += width
        require(len(data) >= pos)
        length = number(data[1:pos])
    require(pos + length <= len(data))
    return kind, data[pos:pos + length], data[pos + length:]


def sequence(data):
    kind, body, tail = element(data)
    require(kind == 6 and not tail)
    return body


def items(data):
    while data:
        kind, body, data = element(data)
        yield kind, body


def uuid(value):
    if len(value) == 16 and value[4:] == BASE:
        value = value[:4]
    return number(value) if len(value) in (2, 4) else None


def uuids(body):
    return {uuid(v) for k, v in items(body) if k == 3}


def continuation(data):
    require(data and data[0] == len(data) - 1 <= 16)
    return data[1:]


def attribute_list(body):
    fields = iter(items(body))
    result = {}
    for kind, key in fields:
        require(kind == 1 and len(key) == 2 and number(key) not in result)
        value = next(fields, None)
        require(value is not None)
        result[number(key)] = value
    return result


class Exchange:
    """One inbound SDP channel. Correlate request, transaction and continuation."""

    def __init__(self, evidence, matches=None):
        self.evidence = evidence
        self.request = None
        self.more = None
        self.parts = bytearray()
        self.matches = set() if matches is None else matches

    def query(self, op, tid, data):
        require(self.request is None and op in (2, 4, 6))
        ids = set()
        if op == 4:
            require(len(data) >= 6)
            if data[:4] in self.matches:
                self.evidence.add("mns_followup")
            rest = data[4:]
        else:
            kind, body, rest = element(data)
            require(kind == 6)
            ids = uuids(body)
            require(ids)
        require(len(rest) >= 3)
        rest = rest[2:]  # max records or attribute bytes
        if op != 2:
            kind, _, rest = element(rest)
            require(kind == 6)
        token = continuation(rest)
        key = op, data[:-len(rest)]
        if token:
            require(self.more == (key, token))
        else:
            self.parts.clear()
        self.more = None
        self.request = op, tid, key, ids
        self.evidence.add("remote_query")
        for service, label in ((MNS, "mns_query"), (MAP, "map_query"), (BROWSE, "browse_query")):
            if service in ids:
                self.evidence.add(label)

    def response(self, op, tid, data):
        require(self.request is not None)
        query, expected, key, ids = self.request
        require(tid == expected)
        self.request = None
        if op == 1:
            self.evidence.add("sdp_error")
            if ids == {MNS}:
                self.evidence.add("direct_mns_error")
            return
        require(op == query + 1 and len(data) >= 3)
        if op == 3:
            require(len(data) >= 5)
            count = number(data[2:4])
            end = 4 + 4 * count
            token = continuation(data[end:])
            if ids == {MNS} and number(data[:2]) == 0 and not token:
                self.evidence.add("mns_no_match")
            if MNS in ids and count:
                require(len(self.matches) + count <= 64)
                self.matches.update(data[i:i+4] for i in range(4, end, 4))
                self.evidence.add("mns_search_hit")
        else:
            end = 2 + number(data[:2])
            token = continuation(data[end:])
            require(len(self.parts) + end - 2 <= 65536)
            self.parts.extend(data[2:end])
            if not token:
                body = sequence(bytes(self.parts))
                self.parts.clear()
                if op == 5:
                    self.record(body)
                else:
                    if not body and ids == {MNS}:
                        self.evidence.add("mns_empty_result")
                    for kind, row in items(body):
                        require(kind == 6)
                        self.record(row, direct=ids == {MNS})
        if token:
            self.more = key, token

    def record(self, body, direct=False):
        attrs = attribute_list(body)
        # A ServiceSearchAttribute request may select just the protocol
        # descriptor. Never borrow a class, name or channel from a prior browse.
        if direct and attrs:
            self.evidence.add("direct_mns_attributes")
        stack = False
        if (direct or 1 in attrs) and 4 in attrs and attrs[4][0] == 6:
            protocols = [list(items(v)) for k, v in items(attrs[4][1]) if k == 6]
            stack = (len(protocols) == 3 and all(p and p[0][0] == 3 for p in protocols)
                     and [uuid(p[0][1]) for p in protocols] == [0x100, 3, 8]
                     and protocols[1][1:] == [(1, bytes([17]))])
        if direct and 4 in attrs:
            self.evidence.add("direct_mns_channel" if stack else "direct_mns_stack_mismatch")
        kind, classes = attrs.get(1, (None, b""))
        if kind != 6 or MNS not in uuids(classes):
            return
        self.evidence.add("mns_class_returned")
        kind, handle = attrs.get(0, (None, b""))
        if kind == 1 and len(handle) == 4 and len(self.matches) < 64:
            self.matches.add(handle)
        # Match Tuxt's named record, not another MNS server or opaque text.
        if attrs.get(0x100) != (4, b"Tuxt MNS"):
            return
        self.evidence.add("tuxt_returned")
        if 4 in attrs and 9 in attrs:
            require(attrs[4][0] == attrs[9][0] == 6)
            profiles = [list(items(v)) for k, v in items(attrs[9][1]) if k == 6]
            if (stack and any(len(p) == 2 and p[0][0] == 3 and uuid(p[0][1]) == MAP
                            and p[1] == (1, bytes([1, 1])) for p in profiles)):
                self.evidence.add("tuxt_rfcomm_confirmed")
                if direct:
                    self.evidence.add("direct_tuxt_confirmed")
            else:
                self.evidence.add("descriptor_mismatch")

    def packet(self, inbound, data):
        require(len(data) >= 5 and number(data[3:5]) == len(data) - 5)
        (self.query if inbound else self.response)(data[0], data[1:3], data[5:])


class Observer:
    """Linux monitor header -> Classic ACL -> peer-initiated L2CAP PSM 1 only."""

    def __init__(self, target):
        require(len(target) == 6)
        self.target = target[::-1]
        self.link = self.pending = self.channel = self.exchange = None
        self.matches = set()
        self.fragments = {}
        self.evidence = set()
        self.done = False

    def wanted(self, head):
        if len(head) < 8:
            return False
        op, index, _ = struct.unpack_from("<HHH", head)
        if op == 3:
            return head[6] in (3, 5)
        if op not in (4, 5) or len(head) < 10:
            return False
        flags = struct.unpack_from("<H", head, 6)[0]
        if self.link != (index, flags & 0xfff) or flags & 0xc000:
            return False
        if flags >> 12 == 1:
            return op in self.fragments
        self.fragments.pop(op, None)
        if len(head) < 14:
            return False
        cid = struct.unpack_from("<H", head, 12)[0]
        return cid == 1 or (self.channel is not None and cid == self.channel[op == 5])

    def packet(self, packet):
        op, index, size = struct.unpack_from("<HHH", packet)
        body = packet[6:]
        require(size == len(body))
        if op == 3:
            require(len(body) >= 5)
            link = index, struct.unpack_from("<H", body, 3)[0]
            if body[2] != 0:
                return
            if body[0] == 3 and len(body) == 13 and body[11] == 1:
                if body[5:11] == self.target:
                    require(self.link is None)
                    self.link = link
                    self.evidence.add("target_link")
                elif link == self.link:
                    raise ValueError
            elif body[0] == 5 and self.link == link:
                self.done = True
            return
        flags, length = struct.unpack_from("<HH", body)
        require(length == len(body) - 4)
        if flags >> 12 == 1:
            total, cid, parts = self.fragments.pop(op)
            parts.extend(body[4:])
        else:
            total, cid = struct.unpack_from("<HH", body, 4)
            parts = bytearray(body[8:])
        require(len(parts) <= total)
        if len(parts) < total:
            self.fragments[op] = total, cid, parts
            return
        if cid == 1:
            self.signal(op == 5, bytes(parts))
        elif self.channel and cid == self.channel[op == 5]:
            self.exchange.packet(op == 5, bytes(parts))

    def signal(self, inbound, data):
        while data:
            code, ident, length = struct.unpack_from("<BBH", data)
            require(len(data) >= 4 + length)
            payload, data = data[4:4+length], data[4+length:]
            if inbound and code == 2:
                psm, remote = struct.unpack("<HH", payload)
                if psm == 1:
                    require(remote >= 64 and not self.channel)
                    self.pending = ident, remote
                    self.evidence.add("peer_sdp_open")
            elif not inbound and code == 3 and self.pending:
                local, remote, result, _ = struct.unpack("<HHHH", payload)
                if self.pending == (ident, remote) and result != 1:
                    self.pending = None
                    if result == 0:
                        require(local >= 64)
                        self.channel = remote, local
                        self.exchange = Exchange(self.evidence, self.matches)
            elif code in (6, 7) and self.channel:
                pair = struct.unpack("<HH", payload)
                if pair in (self.channel, self.channel[::-1]):
                    self.channel = self.exchange = None
                    self.fragments.clear()


def read_one(monitor, observer):
    import socket
    # Peek only through the L2CAP header. Discard unrelated datagrams
    # without copying their payloads (including pairing keys) into Python.
    prefix = monitor.recv(7, socket.MSG_PEEK)
    require(len(prefix) >= 6)
    op = struct.unpack_from("<H", prefix)[0]
    if op not in (3, 4, 5) or (op == 3 and prefix[6:] not in (b"\x03", b"\x05")):
        monitor.recv(1)
        return
    head = monitor.recv(14, socket.MSG_PEEK)
    if observer.wanted(head):
        observer.packet(monitor.recv(65541))
    else:
        monitor.recv(1)


def live():
    import ctypes
    import os
    import re
    import socket
    import sys

    require(os.getuid() != 0 and "CI" not in os.environ and sys.argv[1:] == ["--live"])
    private = sys.stdin.buffer.readline(20).strip()
    require(re.fullmatch(rb"(?:[0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}", private))
    observer = Observer(bytes.fromhex(private.replace(b":", b"").decode()))
    del private
    with socket.socket(socket.AF_BLUETOOTH, socket.SOCK_RAW, socket.BTPROTO_HCI) as monitor:
        monitor.bind((socket.HCI_DEV_NONE, socket.HCI_CHANNEL_MONITOR))
        # Linux CAP_NET_RAW is needed only at bind time. Drop all three
        # capability sets before processing any untrusted input.
        header = (ctypes.c_uint32 * 2)(0x20080522, 0)
        require(ctypes.CDLL(None).capset(header, (ctypes.c_uint32 * 6)()) == 0)
        return observe(monitor, observer)


def observe(monitor, observer):
    import time

    print("sdp_observer=ready", flush=True)
    reported = set()
    start = time.monotonic()
    deadline = start + 180
    while not observer.done:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        monitor.settimeout(remaining)
        try:
            read_one(monitor, observer)
        except TimeoutError:
            break
        for label in sorted(observer.evidence - reported):
            print(f"sdp_{label}_seconds={int(time.monotonic()-start)}", flush=True)
            reported.add(label)
    print("sdp_end=" + ("link_down" if observer.done else "deadline"))
    print("sdp_ios_recognition=unverified")
    return 0 if consistent(observer.evidence) else 1


def consistent(evidence):
    negative = {"descriptor_mismatch", "sdp_error", "mns_no_match", "mns_empty_result",
                "direct_mns_stack_mismatch"}
    return ("tuxt_rfcomm_confirmed" in evidence and not negative.intersection(evidence)
            and ("mns_query" not in evidence or
                 bool({"direct_mns_attributes", "mns_search_hit"}.intersection(evidence))))


if __name__ == "__main__":
    try:
        raise SystemExit(live())
    except Exception:
        print("sdp_observer=incomplete")
        raise SystemExit(2)
