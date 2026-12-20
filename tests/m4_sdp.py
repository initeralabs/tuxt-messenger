# SPDX-License-Identifier: MPL-2.0
"""Synthetic monitor packets only. No Bluetooth calls."""
import contextlib
import importlib.util
import io
from pathlib import Path
import socket
import struct
import unittest
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("watch", ROOT / "tools/m4_sdp.py")
watch = importlib.util.module_from_spec(spec)
spec.loader.exec_module(watch)
TARGET = bytes(range(6))
ALL = bytes.fromhex("35050a0000ffff")
END = bytes(1)


def seq(data):
    return bytes([0x35, len(data)]) + data


def encode(node):
    if node.tag == "sequence":
        return seq(b"".join(map(encode, node)))
    if node.tag == "text":
        data = node.attrib["value"].encode()
        return bytes([0x25, len(data)]) + data
    tag, size = {"uint8": (8, 1), "uint16": (9, 2), "uuid": (0x19, 2)}[node.tag]
    return bytes([tag]) + int(node.attrib["value"], 0).to_bytes(size, "big")


def record():
    xml = ET.parse(ROOT / "crates/providers/bluetooth/src/mns.xml")
    return seq(b"".join(b"\x09" + int(row.attrib["id"], 0).to_bytes(2, "big")
                        + encode(row[0]) for row in xml.getroot()))


def packet(op, data, index=0):
    return struct.pack("<HHH", op, index, len(data)) + data


def pdu(op, data, tid=1):
    return struct.pack(">BHH", op, tid, len(data)) + data


def attrs(data, token=END):
    return len(data).to_bytes(2, "big") + data + token


def request(service=watch.MNS, token=END):
    return seq(b"\x19" + service.to_bytes(2, "big")) + b"\xff\xff" + ALL + token


class Evidence(unittest.TestCase):
    def setUp(self):
        self.observer = watch.Observer(TARGET)
        self.flags = self.observer.evidence
        self.feed(packet(3, bytes([3, 11, 0, 7, 0]) + TARGET[::-1] + bytes([1, 0])))

    def feed(self, data):
        if self.observer.wanted(data[:14]):
            self.observer.packet(data)

    def acl(self, direction, cid, data, split=False, link=7, index=0):
        frame = struct.pack("<HH", len(data), cid) + data
        pieces = [frame[:10], frame[10:]] if split else [frame]
        for i, piece in enumerate(pieces):
            header = struct.pack("<HH", link | (0x1000 if i else 0x2000), len(piece))
            self.feed(packet(direction, header + piece, index))

    def channel(self):
        self.acl(5, 1, struct.pack("<BBHHH", 2, 9, 4, 1, 65))
        self.acl(4, 1, struct.pack("<BBHHHHH", 3, 9, 8, 66, 65, 0, 0))

    def test_live_xml_with_direct_search_and_fragmented_reply(self):
        self.channel()
        self.acl(5, 66, pdu(6, request()), split=True)
        self.acl(4, 65, pdu(7, attrs(seq(record()))), split=True)
        self.assertEqual(self.flags, {"target_link", "peer_sdp_open", "remote_query",
                                     "mns_query", "mns_class_returned", "tuxt_returned",
                                     "tuxt_rfcomm_confirmed", "direct_mns_attributes",
                                     "direct_mns_channel", "direct_tuxt_confirmed"})
        fields = watch.attribute_list(watch.sequence(record()))
        self.assertEqual(fields[6], (6, bytes.fromhex("09656e09006a090100")))
        self.assertEqual(fields[5], (6, bytes.fromhex("191002")))
        self.assertNotIn(0x200, fields)
        self.assertNotIn(0x317, fields)

    def test_browse_continuations_dont_imply_direct_search(self):
        self.channel()
        reply = seq(record())
        token = bytes([1, 8])
        self.acl(5, 66, pdu(6, request(watch.BROWSE)))
        self.acl(4, 65, pdu(7, attrs(reply[:12], token)))
        self.assertNotIn("tuxt_returned", self.flags)
        self.acl(5, 66, pdu(6, request(watch.BROWSE, token), 2))
        self.acl(4, 65, pdu(7, attrs(reply[12:]), 2))
        self.assertIn("browse_query", self.flags)
        self.assertIn("tuxt_rfcomm_confirmed", self.flags)
        self.assertNotIn("mns_query", self.flags)

    def test_late_direct_protocol_only_response_is_independent_of_browse(self):
        self.channel()
        self.acl(5, 66, pdu(6, request(watch.BROWSE)))
        self.acl(4, 65, pdu(7, attrs(seq(record()))))
        fields = watch.attribute_list(watch.sequence(record()))
        query = request().replace(ALL, seq(bytes([9, 0, 4])))
        for tid, channel in [(2, 18), (3, 17)]:
            self.acl(5, 66, pdu(6, query, tid))
            self.assertNotIn("direct_mns_channel", self.flags)
            stack = fields[4][1].replace(bytes([8, 17]), bytes([8, channel]))
            row = seq(bytes([9, 0, 4]) + seq(stack))
            self.acl(4, 65, pdu(7, attrs(seq(row)), tid))
            self.assertIn("direct_mns_attributes", self.flags)
            self.assertNotIn("direct_tuxt_confirmed", self.flags)
        self.assertIn("direct_mns_stack_mismatch", self.flags)
        self.assertIn("direct_mns_channel", self.flags)
        self.assertFalse(watch.consistent(self.flags))

    def test_browse_does_not_mask_unanswered_direct_search(self):
        self.channel()
        self.acl(5, 66, pdu(6, request(watch.BROWSE)))
        self.acl(4, 65, pdu(7, attrs(seq(record()))))
        self.assertTrue(watch.consistent(self.flags))
        self.acl(5, 66, pdu(6, request(), 2))
        self.assertFalse(watch.consistent(self.flags))
        self.acl(4, 65, pdu(1, bytes([0, 3]), 2))
        self.assertIn("direct_mns_error", self.flags)
        self.assertFalse(watch.consistent(self.flags))

    def test_match_and_followup(self):
        self.channel()
        key = bytes(range(4))
        self.acl(5, 66, pdu(2, seq(b"\x1c" + watch.MNS.to_bytes(4, "big")
                                    + watch.BASE) + bytes([0, 8, 0])))
        self.acl(4, 65, pdu(3, bytes([0, 1, 0, 1]) + key + END))
        # A record handle can be used on another SDP channel of this link.
        self.acl(5, 1, struct.pack("<BBHH", 6, 4, 4, 66) + bytes([65, 0]))
        self.channel()
        self.acl(5, 66, pdu(4, key + b"\xff\xff" + ALL + END, 3))
        self.acl(4, 65, pdu(5, attrs(record()), 3))
        self.assertTrue({"mns_search_hit", "mns_followup", "tuxt_returned"} <= self.flags)

    def test_no_inference_from_other_links_or_local_sdp(self):
        self.acl(4, 1, struct.pack("<BBHHH", 2, 1, 4, 1, 65))
        self.acl(5, 1, struct.pack("<BBHHHHH", 3, 1, 8, 66, 65, 0, 0))
        self.acl(4, 66, pdu(6, request()))
        self.assertEqual(self.flags, {"target_link"})
        self.channel()
        self.acl(5, 66, pdu(6, request()), link=8)
        self.acl(5, 66, pdu(6, request()), index=1)
        self.acl(5, 68, pdu(6, request()))
        self.acl(5, 1, struct.pack("<BBHHH", 6, 1, 4, 66, 65))
        self.acl(5, 66, pdu(6, request()))
        self.assertEqual(self.flags, {"target_link", "peer_sdp_open"})

    def test_discard_and_disconnect(self):
        tx, rx = socket.socketpair(type=socket.SOCK_DGRAM)
        with tx, rx:
            tx.send(packet(3, bytes([0x18, 23]) + bytes(23)))
            tx.send(packet(3, bytes([5, 4, 0, 7, 0, 19])))
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                self.assertEqual(watch.observe(rx, self.observer), 1)
            self.assertTrue(self.observer.done)
            self.assertRegex(output.getvalue(), r"^sdp_observer=ready\nsdp_target_link_seconds=\d+\n"
                             r"sdp_end=link_down\nsdp_ios_recognition=unverified\n$")

    def test_malformed_and_unmatched(self):
        self.channel()
        self.acl(5, 66, pdu(6, request()))
        with self.assertRaises(ValueError):
            self.acl(4, 65, pdu(7, attrs(seq(record())), 4))
        self.assertNotIn("tuxt_returned", self.flags)
        with self.assertRaises(ValueError):
            watch.Exchange(set()).packet(True, pdu(6, request(token=bytes([1, 4]))))

    def test_empty_result_and_error_are_distinct(self):
        self.channel()
        self.acl(5, 66, pdu(6, request()))
        self.acl(4, 65, pdu(7, attrs(seq(b""))))
        self.assertIn("mns_empty_result", self.flags)
        self.acl(5, 66, pdu(6, request(watch.MAP)))
        self.acl(4, 65, pdu(1, bytes([0, 3])))
        self.assertIn("sdp_error", self.flags)
        self.assertNotIn("mns_class_returned", self.flags)

    def test_non_target_and_other_attribute_payload_are_ignored(self):
        self.feed(packet(3, bytes([3, 11, 0, 8, 0]) + bytes(6) + bytes([1, 0])))
        self.channel()
        self.acl(5, 66, pdu(6, request(watch.BROWSE)))
        unrelated = seq(bytes.fromhex("0901002503") + bytes.fromhex("191133"))
        self.acl(4, 65, pdu(7, attrs(seq(unrelated))))
        self.assertNotIn("mns_query", self.flags)
        self.assertNotIn("mns_class_returned", self.flags)

    def test_unrelated_name_and_wrong_channel(self):
        self.channel()
        self.acl(5, 66, pdu(6, request()))
        self.acl(4, 65, pdu(7, attrs(seq(record().replace(b"Tuxt", b"Test")))))
        self.assertNotIn("tuxt_returned", self.flags)
        self.acl(5, 66, pdu(6, request()))
        self.acl(4, 65, pdu(7, attrs(seq(record().replace(b"\x08\x11", b"\x08\x12")))))
        self.assertIn("descriptor_mismatch", self.flags)
        self.assertNotIn("tuxt_rfcomm_confirmed", self.flags)


if __name__ == "__main__":
    unittest.main()
