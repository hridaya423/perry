#!/usr/bin/env python3
"""A stand-in for logind on a private bus: owns org.freedesktop.login1 and emits PrepareForSleep(true)
when the trigger file appears. Usage: lab_logind.py <bus address> <trigger file> <log file>."""

import sys
import time
from pathlib import Path

from gi.repository import Gio, GLib

address, trigger, log = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
flags = Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION
bus = Gio.DBusConnection.new_for_address_sync(address, flags, None, None)
bus.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName",
              GLib.Variant("(su)", ("org.freedesktop.login1", 4)), None, Gio.DBusCallFlags.NONE, -1, None)
log.write_text(f"{time.time():.3f} owns org.freedesktop.login1\n")
while not trigger.exists():
    time.sleep(0.1)
bus.emit_signal(None, "/org/freedesktop/login1", "org.freedesktop.login1.Manager", "PrepareForSleep", GLib.Variant("(b)", (True,)))
bus.flush_sync(None)
with log.open("a") as out:
    out.write(f"{time.time():.3f} PrepareForSleep true\n")
time.sleep(30)
