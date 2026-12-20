# SPDX-License-Identifier: MPL-2.0
"""One masked local verification window. Exit before the monitor starts polling."""
import socket
import sys


def prompt(channel, fixture, mode="spare"):
    import gi
    gi.require_version("Gtk", "4.0")
    from gi.repository import Gtk, GLib
    loop = GLib.MainLoop()
    confirm = mode == "permission"
    window = Gtk.Window(title={"spare": "Tuxt · Verify paired iPhone", "target": "Tuxt · Identify test iPhone",
                               "permission": "Tuxt · Permission setup"}[mode])
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
    for side in ("top", "bottom", "start", "end"):
        getattr(box, "set_margin_"+side)(20)
    window.set_child(box)
    if confirm:
        box.append(Gtk.Label(label="Test iPhone paired · Messaging paused · Outbox empty\n"
                             "Check the connection and Show Notifications in Bluetooth settings.\n"
                             "Continue only if connected and the switch is missing.\n\n"
                             "One MAP handshake, then close. No inbox, contacts or sending."))
    else:
        who = "test iPhone" if mode == "target" else "intended iPhone"
        box.append(Gtk.Label(label=f"Type the {who}’s Bluetooth address with colons.\nSettings → General → About → Bluetooth"))
        entry = Gtk.PasswordEntry()
        entry.set_show_peek_icon(False)
        box.append(entry)
    verify = Gtk.Button(label="Resume for permission setup" if confirm else "Verify existing bond")
    cancel = Gtk.Button(label="Cancel")
    box.append(verify)
    box.append(cancel)
    answer = []
    def accept(*args):
        answer.append(b"resume" if confirm else entry.get_text().encode("ascii", "replace"))
        loop.quit()
    verify.connect("clicked", accept)
    if not confirm:
        entry.connect("activate", accept)
    cancel.connect("clicked", lambda *_: loop.quit())
    window.connect("close-request", lambda *_: loop.quit() or True)
    window.present()
    (cancel if confirm else entry).grab_focus()
    if fixture:
        # Exercise a real mapped window before submitting the synthetic answer.
        if not confirm:
            entry.set_text(fixture.decode())
        def respond():
            if not window.get_mapped():
                return True
            (cancel if fixture == b"cancel" else verify).emit("clicked")
            return False
        GLib.timeout_add(350, respond)
    timer = GLib.timeout_add_seconds(150, lambda: loop.quit() or True)
    loop.run()
    GLib.source_remove(timer)
    if not confirm:
        entry.set_text("")
    window.destroy()
    if len(answer) == 1 and len(answer[0]) == (6 if confirm else 17):
        channel.sendall(answer[0])


if __name__ == "__main__":
    # Never use stdout, argv or the environment for the answer.
    with socket.socket(fileno=int(sys.argv[1])) as channel:
        prompt(channel, sys.stdin.buffer.read(18), *sys.argv[2:])
