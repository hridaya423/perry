#!/usr/bin/env python3
"""The lab's test window: a GTK text editor that writes its text to <file> on every change.

Usage: notes.py <file> [title] [--password]
--password adds a password field below the text, which writes what it receives to <file>.password.
"""

import sys

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk

arguments = [argument for argument in sys.argv[1:] if argument != "--password"]
PATH = arguments[0]
TITLE = arguments[1] if len(arguments) > 1 else "Lab Notes"
PASSWORD = "--password" in sys.argv

GLib.set_prgname("perry-lab-notes")
GLib.set_application_name(TITLE)
window = Gtk.Window(title=TITLE)
window.set_default_size(640, 420)
window.move(400, 200)
window.connect("destroy", Gtk.main_quit)

menu_bar = Gtk.MenuBar()
for name, items in (("File", ("New", "Open", "Save", "Quit")), ("Edit", ("Undo", "Copy", "Paste")), ("Help", ("About",))):
    top = Gtk.MenuItem(label=name)
    menu = Gtk.Menu()
    for item in items:
        entry = Gtk.MenuItem(label=item)
        if item == "Quit":
            entry.connect("activate", lambda *_: Gtk.main_quit())
        menu.append(entry)
    top.set_submenu(menu)
    menu_bar.append(top)

buffer = Gtk.TextBuffer()
try:
    with open(PATH, encoding="utf-8") as existing:
        buffer.set_text(existing.read())
except FileNotFoundError:
    pass


def save(_buffer):
    with open(PATH, "w", encoding="utf-8") as out:
        out.write(buffer.get_text(buffer.get_start_iter(), buffer.get_end_iter(), True))


buffer.connect("changed", save)
view = Gtk.TextView(buffer=buffer)
view.get_accessible().set_name("Notes")
scroller = Gtk.ScrolledWindow()
scroller.add(view)
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
box.pack_start(menu_bar, False, False, 0)
box.pack_start(scroller, True, True, 0)
if PASSWORD:
    secret = Gtk.Entry(visibility=False, input_purpose=Gtk.InputPurpose.PASSWORD, placeholder_text="Password")
    secret.get_accessible().set_name("Password")

    def keep(entry):
        with open(PATH + ".password", "w", encoding="utf-8") as out:
            out.write(entry.get_text())

    secret.connect("changed", keep)
    box.pack_start(secret, False, False, 6)
window.add(box)
window.show_all()
if PASSWORD:
    secret.grab_focus()
else:
    view.grab_focus()
Gtk.main()
