#!/usr/bin/env python3
"""A lab notification server: owns org.freedesktop.Notifications on the session bus, logs every
Notify call as a JSON line, and presses a button when a "<id> <action key>" line is appended to the
control file. Usage: lab_notifyd.py <log.jsonl> <control>"""
import json
import sys
from pathlib import Path

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib

NAME = "org.freedesktop.Notifications"
PATH = "/org/freedesktop/Notifications"
XML = f"""<node><interface name='{NAME}'>
<method name='Notify'><arg type='s' direction='in'/><arg type='u' direction='in'/><arg type='s' direction='in'/>
<arg type='s' direction='in'/><arg type='s' direction='in'/><arg type='as' direction='in'/><arg type='a{{sv}}' direction='in'/>
<arg type='i' direction='in'/><arg type='u' direction='out'/></method>
<method name='CloseNotification'><arg type='u' direction='in'/></method>
<method name='GetCapabilities'><arg type='as' direction='out'/></method>
<method name='GetServerInformation'><arg type='s' direction='out'/><arg type='s' direction='out'/>
<arg type='s' direction='out'/><arg type='s' direction='out'/></method>
<signal name='ActionInvoked'><arg type='u'/><arg type='s'/></signal>
<signal name='NotificationClosed'><arg type='u'/><arg type='u'/></signal>
</interface></node>"""

log, control = Path(sys.argv[1]), Path(sys.argv[2])
state = {"next": 1, "handled": 0, "connection": None}


def call(connection, sender, path, interface, method, parameters, invocation):
    if method == "Notify":
        app, _, _, summary, body, actions, _, _ = parameters.unpack()
        number = state["next"]
        state["next"] += 1
        pairs = [{"key": actions[i], "title": actions[i + 1]} for i in range(0, len(actions) - 1, 2)]
        with log.open("a") as out:
            out.write(json.dumps({"id": number, "app": app, "summary": summary, "body": body, "actions": pairs}) + "\n")
        invocation.return_value(GLib.Variant("(u)", (number,)))
    elif method == "GetCapabilities":
        invocation.return_value(GLib.Variant("(as)", (["actions", "body"],)))
    elif method == "GetServerInformation":
        invocation.return_value(GLib.Variant("(ssss)", ("perry-lab", "perry", "1", "1.2")))
    else:
        invocation.return_value(None)


def acquired(connection, name):
    state["connection"] = connection
    connection.register_object(PATH, Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0], call, None, None)


def poll():
    if state["connection"] is None:
        return True
    lines = control.read_text().splitlines() if control.exists() else []
    for line in lines[state["handled"]:]:
        number, key = line.split(" ", 1)
        state["connection"].emit_signal(None, PATH, NAME, "ActionInvoked", GLib.Variant("(us)", (int(number), key)))
        with log.open("a") as out:
            out.write(json.dumps({"invoked": int(number), "key": key}) + "\n")
    state["handled"] = len(lines)
    return True


Gio.bus_own_name(Gio.BusType.SESSION, NAME, Gio.BusNameOwnerFlags.REPLACE, acquired, None, None)
GLib.timeout_add(100, poll)
GLib.MainLoop().run()
