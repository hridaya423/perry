"""The Linux torture fixture: the controls of scripts/lab/torture-fixture, logging the same lines.

Usage: python3 torture.py <log> [title] [torture|hybrid|screen]
"""
import base64
import hashlib
import os
import sys
import time

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GdkX11", "3.0")
from gi.repository import Gdk, GdkX11, GLib, Gtk

try:
    try:
        gi.require_version("WebKit2", "4.1")
    except ValueError:
        gi.require_version("WebKit2", "4.0")
    from gi.repository import WebKit2
except (ValueError, ImportError):
    WebKit2 = None

LOG = sys.argv[1]
TITLE = sys.argv[2] if len(sys.argv) > 2 else "Perry Torture Fixture"
KIND = sys.argv[3] if len(sys.argv) > 3 else "torture"


def log(line):
    with open(LOG, "a", encoding="utf-8") as handle:
        handle.write(line + "\n")


def encoded(text):
    return base64.b64encode(text.encode("utf-8")).decode("ascii")


class Tracked:
    def __init__(self):
        self.mouse = 0.0
        self.key = 0.0

    def watch(self, widget):
        widget.connect("button-release-event", lambda *_: setattr(self, "mouse", time.monotonic()) or False)
        widget.connect("key-release-event", lambda *_: setattr(self, "key", time.monotonic()) or False)

    def via(self):
        now = time.monotonic()
        if now - self.mouse < 0.4:
            return "mouse"
        if now - self.key < 0.4:
            return "key"
        return "ax"


def button(fixed, text, x, y, width, height, pressed, mouse_only=False):
    widget = Gtk.Button(label=text)
    widget.set_size_request(width, height)
    tracked = Tracked()
    tracked.watch(widget)

    def clicked(_):
        if mouse_only and tracked.via() != "mouse":
            return
        pressed(widget, tracked.via())

    widget.connect("clicked", clicked)
    fixed.put(widget, x, y)
    return widget


def label(fixed, text, x, y):
    widget = Gtk.Label(label=text)
    fixed.put(widget, x, y)


class Canvas(Gtk.DrawingArea):
    def __init__(self, width, height, click_count=True):
        super().__init__()
        self.set_size_request(width, height)
        self.add_events(Gdk.EventMask.BUTTON_PRESS_MASK | Gdk.EventMask.BUTTON_RELEASE_MASK | Gdk.EventMask.POINTER_MOTION_MASK)
        self.start = None
        self.dragged = False
        self.clicks = 1
        self.hue = 0.1
        self.click_count = click_count
        self.connect("draw", self.draw)
        self.connect("button-press-event", self.press)
        self.connect("motion-notify-event", self.motion)
        self.connect("button-release-event", self.release)

    def draw(self, _, context):
        context.set_source_rgb(0.9, 0.6 + self.hue / 3, 0.35)
        context.paint()

    def press(self, _, event):
        if event.type == Gdk.EventType.DOUBLE_BUTTON_PRESS:
            self.clicks = 2
            return True
        if event.type == Gdk.EventType.BUTTON_PRESS:
            self.start = (int(event.x), int(event.y))
            self.dragged = False
            self.clicks = 1
        return True

    def motion(self, _, event):
        if self.start and (abs(event.x - self.start[0]) > 2 or abs(event.y - self.start[1]) > 2):
            self.dragged = True
        return True

    def release(self, _, event):
        if not self.start:
            return True
        end = (int(event.x), int(event.y))
        if event.button == 3:
            log(f"canvas-right {end[0]} {end[1]}")
        elif self.dragged:
            log(f"canvas-drag {self.start[0]} {self.start[1]} {end[0]} {end[1]}")
        else:
            log(f"canvas-click {end[0]} {end[1]}" + (f" {self.clicks}" if self.click_count else ""))
        self.start = None
        self.hue = (self.hue + 0.27) % 1
        self.queue_draw()
        return True


def report_ready(window):
    gdk_window = window.get_window()
    frame = gdk_window.get_frame_extents()
    _, x, y = gdk_window.get_origin()
    log(f"client {x - frame.x} {y - frame.y} {frame.width} {frame.height}")
    log(f"ready {os.getpid()} {gdk_window.get_xid()}")
    return False


def torture():
    window = Gtk.Window(title=TITLE)
    window.set_default_size(900, 720)
    window.set_resizable(False)
    window.move(80, 80)
    fixed = Gtk.Fixed()
    window.add(fixed)

    button(fixed, "Works", 20, 20, 120, 32, lambda _, via: log(f"works {via}"))
    button(fixed, "Inert", 150, 20, 120, 32, lambda _, via: log(f"inert {via}"), mouse_only=True)
    button(fixed, "Send", 280, 20, 120, 32, lambda _, via: log(f"send {via}"), mouse_only=True)
    icon = button(fixed, "", 410, 20, 44, 32, lambda _, via: log(f"icon {via}"), mouse_only=True)
    icon.set_image(Gtk.Image.new_from_icon_name("star-new-symbolic", Gtk.IconSize.BUTTON))

    def slow(_, via):
        log(f"slow begin {via}")
        time.sleep(4)
        log("slow done")

    button(fixed, "Slow", 470, 20, 100, 32, slow)

    def later(widget, via):
        log(f"later {via}")
        GLib.timeout_add(1500, lambda: widget.set_label("Later done") or False)

    button(fixed, "Later", 580, 20, 120, 32, later)

    def open_sheet(_, via):
        log(f"sheet open {via}")
        sheet = Gtk.Dialog(title="Fixture sheet", transient_for=window, modal=True)
        sheet.add_button("Continue", Gtk.ResponseType.OK)
        sheet.add_button("Go back", Gtk.ResponseType.CANCEL)

        def answered(dialog, response):
            log("sheet continue" if response == Gtk.ResponseType.OK else "sheet back")
            dialog.destroy()

        sheet.connect("response", answered)
        sheet.show_all()

    button(fixed, "Open Sheet", 710, 20, 160, 32, open_sheet)

    for index in range(1, 5):
        row = Gtk.Box(spacing=10)
        row.pack_start(Gtk.Label(label=f"Row {index}"), False, False, 0)
        delete = Gtk.Button(label="Delete")
        tracked = Tracked()
        tracked.watch(delete)

        def deleted(_, tag=index, row=row, tracked=tracked):
            log(f"delete {tag} {tracked.via()}")
            row.destroy()

        delete.connect("clicked", deleted)
        row.pack_start(delete, False, False, 0)
        fixed.put(row, 20, 70 + (index - 1) * 42)

    label(fixed, "Name", 300, 74)
    name = Gtk.Entry()
    name.set_size_request(300, 26)
    name.get_accessible().set_name("Name")
    name.connect("changed", lambda entry: log(f"name {encoded(entry.get_text())}"))
    fixed.put(name, 380, 70)

    label(fixed, "Password", 300, 114)
    password = Gtk.Entry()
    password.set_visibility(False)
    password.set_size_request(300, 26)
    password.get_accessible().set_name("Password")
    password.connect(
        "changed",
        lambda entry: log(f"password {hashlib.sha256(entry.get_text().encode('utf-8')).hexdigest()} {len(entry.get_text())}"),
    )
    fixed.put(password, 380, 110)

    checkbox = Gtk.CheckButton(label="Dark Mode")
    checked = Tracked()
    checked.watch(checkbox)
    checkbox.connect("toggled", lambda box: log(f"checkbox {'on' if box.get_active() else 'off'} {checked.via()}"))
    fixed.put(checkbox, 300, 150)

    popup = Gtk.ComboBoxText()
    for item in ("Small", "Medium", "Large"):
        popup.append_text(item)
    popup.set_active(0)
    popup.set_size_request(160, 28)
    popup.get_accessible().set_name("Size")
    popup.connect("changed", lambda combo: log(f"popup {combo.get_active_text()} ax"))
    fixed.put(popup, 480, 148)

    label(fixed, "Notes", 300, 190)
    notes_scroll = Gtk.ScrolledWindow()
    notes_scroll.set_size_request(500, 90)
    notes = Gtk.TextView()
    notes.get_accessible().set_name("Notes")
    buffer = notes.get_buffer()
    buffer.connect("changed", lambda b: log(f"notes {encoded(b.get_text(b.get_start_iter(), b.get_end_iter(), True))}"))
    notes_scroll.add(notes)
    fixed.put(notes_scroll, 380, 186)

    fixed.put(Canvas(400, 200), 20, 300)

    table_scroll = Gtk.ScrolledWindow()
    table_scroll.set_size_request(200, 200)
    store = Gtk.ListStore(str)
    for row in range(1, 101):
        store.append([f"Item {row}"])
    table = Gtk.TreeView(model=store)
    table.append_column(Gtk.TreeViewColumn("Items", Gtk.CellRendererText(), text=0))
    table.get_accessible().set_name("Items")
    selected = Tracked()
    selected.watch(table)

    def selection_changed(selection):
        _, rows = selection.get_selected_rows()
        if rows:
            log(f"select {rows[0].get_indices()[0] + 1} {selected.via()}")

    table.get_selection().connect("changed", selection_changed)
    table_scroll.add(table)
    fixed.put(table_scroll, 440, 300)

    if WebKit2 is not None:
        manager = WebKit2.UserContentManager()
        manager.register_script_message_handler("fixture")
        manager.connect("script-message-received::fixture", lambda _, result: log(result.get_js_value().to_string()))
        web = WebKit2.WebView.new_with_user_content_manager(manager)
        web.set_size_request(220, 200)
        post = "window.webkit.messageHandlers.fixture.postMessage"
        web.load_html(
            "<html><body style='font: 14px sans-serif; margin: 8px'>"
            "<label for='q'>Search</label><br>"
            f"<input id='q' aria-label='Search' style='width: 180px' oninput=\"{post}('web-input ' + btoa(unescape(encodeURIComponent(this.value))))\"><br><br>"
            f"<button id='go' onclick=\"{post}('web-go ' + btoa(unescape(encodeURIComponent(document.getElementById('q').value))))\">Go</button> "
            f"<a href='#' id='more' onclick=\"{post}('web-link'); return false\">More results</a></body></html>",
            None,
        )
        fixed.put(web, 660, 300)
    else:
        log("web-unavailable")

    label(fixed, "Status: idle", 20, 520)
    return window


def hybrid():
    window = Gtk.Window(title="Perry Hybrid Fixture")
    window.set_default_size(520, 360)
    window.set_resizable(False)
    window.move(120, 200)
    fixed = Gtk.Fixed()
    window.add(fixed)
    fixed.put(Canvas(480, 240, click_count=False), 20, 20)
    counts = {"works": 0, "inert": 0, "send": 0}

    def pressed(name, logged):
        def handler(widget, via):
            counts[name] += 1
            log(logged(via))
            widget.set_label(f"{name.title()} {counts[name]}")

        return handler

    button(fixed, "Works", 20, 290, 140, 40, pressed("works", lambda via: f"works {'mouse' if via == 'mouse' else 'ax'}"))
    button(fixed, "Inert", 190, 290, 140, 40, pressed("inert", lambda _: "inert mouse"), mouse_only=True)
    button(fixed, "Send", 360, 290, 140, 40, pressed("send", lambda _: "send mouse"), mouse_only=True)
    return window


def screen():
    window = Gtk.Window(title=TITLE)
    window.set_default_size(700, 300)
    window.set_resizable(False)
    window.move(160, 160)
    marker = Gtk.Label()
    marker.set_markup("<span size='xx-large' foreground='black'>Perry screen capture fixture 001</span>")
    background = Gtk.EventBox()
    background.override_background_color(Gtk.StateFlags.NORMAL, Gdk.RGBA(1, 1, 1, 1))
    background.add(marker)
    window.add(background)
    return window


window = {"hybrid": hybrid, "screen": screen}.get(KIND, torture)()
window.connect("destroy", Gtk.main_quit)
window.show_all()
GLib.timeout_add(300, report_ready, window)
Gtk.main()
