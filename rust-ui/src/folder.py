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
        uri, = portal.open_file_finish(result).unpack()["uris"]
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
portal.open_file(None, "Choose a sketchbook folder", None, None, None,
                 Xdp.OpenFileFlags.DIRECTORY, cancel, done)
loop.run()
sys.exit(status)
