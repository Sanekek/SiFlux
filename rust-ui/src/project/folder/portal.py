"""Single desktop portal request over D-Bus (Gio/GLib only; no libportal required).
The parent closes stdin on cancellation."""
import os
import signal
import sys

signal.alarm(305)  # Backstop if the portal or its bindings stop responding.

from gi.repository import Gio, GLib

loop = GLib.MainLoop()
status = 1
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
sender = bus.get_unique_name().lstrip(":").replace(".", "_")
token = f"siflux_{os.getpid()}_{os.urandom(4).hex()}"
req_path = f"/org/freedesktop/portal/desktop/request/{sender}/{token}"


def close_request(*_):
    try:
        bus.call_sync(
            "org.freedesktop.portal.Desktop",
            req_path,
            "org.freedesktop.portal.Request",
            "Close",
            None,
            None,
            Gio.DBusCallFlags.NONE,
            1000,
            None,
        )
    except Exception:
        pass
    loop.quit()
    return False


def on_response(_conn, _sender, _path, _iface, _signal, params):
    global status
    try:
        response, results = params.unpack()
        if response == 1:
            status = 2
        elif response == 0:
            uris = results.get("uris", [])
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
            elif uris:
                path, host = GLib.filename_from_uri(uris[0])
                encoded = os.fsencode(path)
                if not host and os.path.isabs(path) and len(encoded) < 4096:
                    sys.stdout.buffer.write(encoded)
                    status = 0
    except Exception:
        status = 1
    finally:
        loop.quit()


bus.signal_subscribe(
    "org.freedesktop.portal.Desktop",
    "org.freedesktop.portal.Request",
    "Response",
    req_path,
    None,
    Gio.DBusSignalFlags.NONE,
    on_response,
)

GLib.io_add_watch(0, GLib.IO_HUP, close_request)
GLib.timeout_add_seconds(300, close_request)

options = {"handle_token": GLib.Variant("s", token)}
if sys.argv[2] == "folder":
    options["directory"] = GLib.Variant("b", True)
elif sys.argv[2] == "zip":
    options["filters"] = GLib.Variant("a(sa(us))", [("Zip archives", [(0, "*.[zZ][iI][pP]")])])
elif sys.argv[2] == "images":
    options["multiple"] = GLib.Variant("b", True)
    options["filters"] = GLib.Variant(
        "a(sa(us))",
        [(
            "Images",
            [
                (0, "*.[pP][nN][gG]"),
                (0, "*.[jJ][pP][gG]"),
                (0, "*.[jJ][pP][eE][gG]"),
                (0, "*.[bB][mM][pP]"),
            ],
        )],
    )

bus.call_sync(
    "org.freedesktop.portal.Desktop",
    "/org/freedesktop/portal/desktop",
    "org.freedesktop.portal.FileChooser",
    "OpenFile",
    GLib.Variant("(ssa{sv})", ("", sys.argv[1], options)),
    GLib.VariantType("(o)"),
    Gio.DBusCallFlags.NONE,
    5000,
    None,
)
loop.run()
sys.exit(status)
