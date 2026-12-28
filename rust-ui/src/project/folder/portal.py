"""Single desktop portal request. The parent closes stdin on cancellation."""
import os
import signal
import sys

signal.alarm(305)  # Backstop if the portal or its bindings stop responding.

import gi
gi.require_version("Xdp", "1.0")
from gi.repository import Gio, GLib, Xdp

loop = GLib.MainLoop()
cancel = Gio.Cancellable()
status = 1


def done(portal, result):
    global status
    try:
        uris = portal.open_file_finish(result).unpack()["uris"]
        if sys.argv[2] == "images":
            out = []
            for uri in uris[:16]:
                path, host = GLib.filename_from_uri(uri)
                encoded = os.fsencode(path)
                if not host and os.path.isabs(path) and len(encoded) < 4096:
                    out.append(encoded)
            if out:
                sys.stdout.buffer.write(b"\0".join(out))
                status = 0
        else:
            uri, = uris
            path, host = GLib.filename_from_uri(uri)
            if not host and os.path.isabs(path) and len(os.fsencode(path)) < 4096:
                sys.stdout.buffer.write(os.fsencode(path))
                status = 0
    except GLib.Error as error:
        if error.matches(Gio.io_error_quark(), Gio.IOErrorEnum.CANCELLED):
            status = 2
    finally:
        loop.quit()


GLib.io_add_watch(0, GLib.IO_HUP, lambda *_: cancel.cancel())
GLib.timeout_add_seconds(300, cancel.cancel)
portal = Xdp.Portal.new()
flags, filters = Xdp.OpenFileFlags.DIRECTORY, None
if sys.argv[2] == "zip":
    flags = Xdp.OpenFileFlags.NONE
    filters = GLib.Variant("a(sa(us))", [("Zip archives", [(0, "*.[zZ][iI][pP]")])])
elif sys.argv[2] == "images":
    flags = Xdp.OpenFileFlags.MULTIPLE
    filters = GLib.Variant("a(sa(us))", [(
        "Images",
        [
            (0, "*.[pP][nN][gG]"),
            (0, "*.[jJ][pP][gG]"),
            (0, "*.[jJ][pP][eE][gG]"),
            (0, "*.[bB][mM][pP]"),
        ],
    )])
portal.open_file(None, sys.argv[1], filters, None, None, flags, cancel, done)
loop.run()
sys.exit(status)
