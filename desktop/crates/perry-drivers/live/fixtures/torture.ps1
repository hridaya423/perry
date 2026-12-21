# The Windows torture fixture: the controls of scripts/lab/torture-fixture, logging the same lines.
# Usage: powershell -STA -File torture.ps1 <log> [title] [torture|hybrid|screen]
param([string]$Log, [string]$Title = "Perry Torture Fixture", [string]$Kind = "torture")

Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Windows.Forms;

[ComVisible(true)]
public class FixtureBridge {
    public void post(string line) { Fixture.Log(line); }
}

public class TrackedButton : Button {
    public bool MouseOnly;
    public DateTime LastMouse = DateTime.MinValue;
    public DateTime LastKey = DateTime.MinValue;
    protected override void OnMouseUp(MouseEventArgs e) { LastMouse = DateTime.UtcNow; base.OnMouseUp(e); }
    protected override void OnKeyUp(KeyEventArgs e) { LastKey = DateTime.UtcNow; base.OnKeyUp(e); }
    public string Via() {
        if ((DateTime.UtcNow - LastMouse).TotalMilliseconds < 400) return "mouse";
        if ((DateTime.UtcNow - LastKey).TotalMilliseconds < 400) return "key";
        return "ax";
    }
    public bool Ignores() { return MouseOnly && Via() != "mouse"; }
}

public class Canvas : Panel {
    Point? start; bool dragged; int clicks; int hue;
    public bool LogClickCount = true;
    public Canvas() { DoubleBuffered = true; BackColor = Color.FromArgb(230, 200, 90); }
    protected override AccessibleObject CreateAccessibilityInstance() { return new Silent(this); }
    class Silent : ControlAccessibleObject {
        public Silent(Control owner) : base(owner) { }
        public override int GetChildCount() { return 0; }
        public override AccessibleRole Role { get { return AccessibleRole.Graphic; } }
    }
    protected override void OnMouseDown(MouseEventArgs e) { start = e.Location; dragged = false; clicks = e.Clicks; base.OnMouseDown(e); }
    protected override void OnMouseMove(MouseEventArgs e) {
        if (start.HasValue && e.Button == MouseButtons.Left && (Math.Abs(e.X - start.Value.X) > 2 || Math.Abs(e.Y - start.Value.Y) > 2)) dragged = true;
        base.OnMouseMove(e);
    }
    protected override void OnMouseUp(MouseEventArgs e) {
        if (!start.HasValue) return;
        if (e.Button == MouseButtons.Right) { Fixture.Log("canvas-right " + e.X + " " + e.Y); return; }
        if (dragged) Fixture.Log("canvas-drag " + start.Value.X + " " + start.Value.Y + " " + e.X + " " + e.Y);
        else Fixture.Log("canvas-click " + e.X + " " + e.Y + (LogClickCount ? " " + clicks : ""));
        start = null;
        hue = (hue + 70) % 255;
        BackColor = Color.FromArgb(230, (200 + hue) % 255, 90);
    }
}

public static class Fixture {
    static string logPath;
    static readonly object gate = new object();
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr hwnd, int attribute, out RECT value, int size);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr hwnd, ref POINT point);
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] struct POINT { public int X, Y; }

    public static void Log(string line) {
        lock (gate) { File.AppendAllText(logPath, line + "\n", new UTF8Encoding(false)); }
    }
    static string Encoded(string text) { return Convert.ToBase64String(Encoding.UTF8.GetBytes(text)); }
    static string Digest(string text) {
        using (var sha = SHA256.Create()) {
            var hex = new StringBuilder();
            foreach (var b in sha.ComputeHash(Encoding.UTF8.GetBytes(text))) hex.Append(b.ToString("x2"));
            return hex.ToString();
        }
    }

    static TrackedButton MakeButton(Control parent, string text, Rectangle frame, bool mouseOnly, Action<TrackedButton> pressed) {
        var button = new TrackedButton { Text = text, Bounds = frame, MouseOnly = mouseOnly };
        button.Click += (s, e) => { if (!button.Ignores()) pressed(button); };
        parent.Controls.Add(button);
        return button;
    }

    static void Label(Control parent, string text, Rectangle frame) {
        parent.Controls.Add(new Label { Text = text, Bounds = frame });
    }

    static void ReportReady(Form window) {
        RECT frame;
        DwmGetWindowAttribute(window.Handle, 9, out frame, Marshal.SizeOf(typeof(RECT)));
        var origin = new POINT();
        ClientToScreen(window.Handle, ref origin);
        Log("client " + (origin.X - frame.Left) + " " + (origin.Y - frame.Top) + " " + (frame.Right - frame.Left) + " " + (frame.Bottom - frame.Top));
        Log("ready " + System.Diagnostics.Process.GetCurrentProcess().Id + " " + window.Handle.ToInt64());
    }

    public static void Run(string log, string title, string kind) {
        logPath = log;
        SetProcessDPIAware();
        Application.EnableVisualStyles();
        if (kind == "hybrid") { RunHybrid(title); return; }
        if (kind == "screen") { RunScreen(title); return; }
        var window = new Form { Text = title, FormBorderStyle = FormBorderStyle.FixedSingle, MaximizeBox = false, ClientSize = new Size(900, 720), StartPosition = FormStartPosition.Manual, Location = new Point(80, 80), ShowInTaskbar = true };
        MakeButton(window, "Works", new Rectangle(20, 20, 120, 32), false, b => Log("works " + b.Via()));
        MakeButton(window, "Inert", new Rectangle(150, 20, 120, 32), true, b => Log("inert " + b.Via()));
        MakeButton(window, "Send", new Rectangle(280, 20, 120, 32), true, b => Log("send " + b.Via()));
        MakeButton(window, "", new Rectangle(410, 20, 44, 32), true, b => Log("icon " + b.Via()));
        MakeButton(window, "Slow", new Rectangle(470, 20, 100, 32), false, b => { Log("slow begin " + b.Via()); Thread.Sleep(4000); Log("slow done"); });
        MakeButton(window, "Later", new Rectangle(580, 20, 120, 32), false, b => {
            Log("later " + b.Via());
            var timer = new System.Windows.Forms.Timer { Interval = 1500 };
            timer.Tick += (s, e) => { timer.Stop(); b.Text = "Later done"; };
            timer.Start();
        });
        MakeButton(window, "Open Sheet", new Rectangle(710, 20, 160, 32), false, b => {
            Log("sheet open " + b.Via());
            var sheet = new Form { Text = "Fixture sheet", ClientSize = new Size(300, 120), StartPosition = FormStartPosition.CenterParent, FormBorderStyle = FormBorderStyle.FixedDialog, ShowInTaskbar = false };
            var result = "sheet back";
            MakeButton(sheet, "Continue", new Rectangle(20, 60, 120, 32), false, c => { result = "sheet continue"; sheet.Close(); });
            MakeButton(sheet, "Go back", new Rectangle(160, 60, 120, 32), false, c => sheet.Close());
            sheet.FormClosed += (s, e) => Log(result);
            sheet.Show(window);
        });

        for (int index = 1; index <= 4; index++) {
            var row = new Panel { Bounds = new Rectangle(20, 70 + (index - 1) * 42, 260, 36) };
            Label(row, "Row " + index, new Rectangle(0, 8, 80, 20));
            int tag = index;
            MakeButton(row, "Delete", new Rectangle(90, 2, 100, 32), false, b => { Log("delete " + tag + " " + b.Via()); window.Controls.Remove(row); });
            window.Controls.Add(row);
        }

        Label(window, "Name", new Rectangle(300, 74, 80, 20));
        var name = new TextBox { Bounds = new Rectangle(380, 70, 300, 26), AccessibleName = "Name" };
        name.TextChanged += (s, e) => Log("name " + Encoded(name.Text));
        window.Controls.Add(name);

        Label(window, "Password", new Rectangle(300, 114, 80, 20));
        var password = new TextBox { Bounds = new Rectangle(380, 110, 300, 26), AccessibleName = "Password", UseSystemPasswordChar = true };
        password.TextChanged += (s, e) => Log("password " + Digest(password.Text) + " " + password.Text.Length);
        window.Controls.Add(password);

        var checkbox = new CheckBox { Text = "Dark Mode", Bounds = new Rectangle(300, 150, 160, 24) };
        DateTime checkboxMouse = DateTime.MinValue;
        checkbox.MouseUp += (s, e) => checkboxMouse = DateTime.UtcNow;
        checkbox.CheckedChanged += (s, e) => Log("checkbox " + (checkbox.Checked ? "on" : "off") + " " + ((DateTime.UtcNow - checkboxMouse).TotalMilliseconds < 400 ? "mouse" : "ax"));
        window.Controls.Add(checkbox);

        var popup = new ComboBox { Bounds = new Rectangle(480, 148, 160, 28), DropDownStyle = ComboBoxStyle.DropDownList, AccessibleName = "Size" };
        popup.Items.AddRange(new object[] { "Small", "Medium", "Large" });
        popup.SelectedIndex = 0;
        popup.SelectedIndexChanged += (s, e) => Log("popup " + popup.SelectedItem + " ax");
        window.Controls.Add(popup);

        Label(window, "Notes", new Rectangle(300, 190, 80, 20));
        var notes = new TextBox { Bounds = new Rectangle(380, 186, 500, 90), Multiline = true, AcceptsReturn = true, AcceptsTab = true, ScrollBars = ScrollBars.Vertical, AccessibleName = "Notes" };
        notes.TextChanged += (s, e) => Log("notes " + Encoded(notes.Text.Replace("\r\n", "\n")));
        window.Controls.Add(notes);

        window.Controls.Add(new Canvas { Bounds = new Rectangle(20, 300, 400, 200) });

        var table = new ListBox { Bounds = new Rectangle(440, 300, 200, 200), AccessibleName = "Items", IntegralHeight = false };
        for (int row = 1; row <= 100; row++) table.Items.Add("Item " + row);
        DateTime tableMouse = DateTime.MinValue;
        table.MouseUp += (s, e) => tableMouse = DateTime.UtcNow;
        table.SelectedIndexChanged += (s, e) => { if (table.SelectedIndex >= 0) Log("select " + (table.SelectedIndex + 1) + " " + ((DateTime.UtcNow - tableMouse).TotalMilliseconds < 400 ? "mouse" : "ax")); };
        window.Controls.Add(table);

        var web = new WebBrowser { Bounds = new Rectangle(660, 300, 220, 200), ScriptErrorsSuppressed = true, ObjectForScripting = new FixtureBridge() };
        web.DocumentText = "<html><head><meta http-equiv='X-UA-Compatible' content='IE=edge'></head><body style='font: 14px Segoe UI; margin: 8px'>" +
            "<label for='q'>Search</label><br>" +
            "<input id='q' aria-label='Search' style='width: 180px' oninput=\"window.external.post('web-input ' + btoa(unescape(encodeURIComponent(this.value))))\"><br><br>" +
            "<button id='go' onclick=\"window.external.post('web-go ' + btoa(unescape(encodeURIComponent(document.getElementById('q').value))))\">Go</button> " +
            "<a href='#' id='more' onclick=\"window.external.post('web-link'); return false\">More results</a></body></html>";
        window.Controls.Add(web);

        Label(window, "Status: idle", new Rectangle(20, 520, 300, 20));
        window.Shown += (s, e) => ReportReady(window);
        Application.Run(window);
    }

    static void RunScreen(string title) {
        var window = new Form { Text = title, FormBorderStyle = FormBorderStyle.FixedSingle, MaximizeBox = false, ClientSize = new Size(700, 300), StartPosition = FormStartPosition.Manual, Location = new Point(160, 160), BackColor = Color.White };
        window.Controls.Add(new Label { Text = "Perry screen capture fixture 001", Font = new Font("Segoe UI", 24), ForeColor = Color.Black, AutoSize = true, Location = new Point(30, 110) });
        window.Shown += (s, e) => ReportReady(window);
        Application.Run(window);
    }

    static void RunHybrid(string title) {
        var window = new Form { Text = "Perry Hybrid Fixture", FormBorderStyle = FormBorderStyle.FixedSingle, MaximizeBox = false, ClientSize = new Size(520, 360), StartPosition = FormStartPosition.Manual, Location = new Point(120, 200) };
        window.Controls.Add(new Canvas { Bounds = new Rectangle(20, 20, 480, 240), LogClickCount = false });
        int works = 0, inert = 0, send = 0;
        MakeButton(window, "Works", new Rectangle(20, 290, 140, 40), false, b => { works++; Log("works " + (b.Via() == "mouse" ? "mouse" : "ax")); b.Text = "Works " + works; });
        MakeButton(window, "Inert", new Rectangle(190, 290, 140, 40), true, b => { inert++; Log("inert mouse"); b.Text = "Inert " + inert; });
        MakeButton(window, "Send", new Rectangle(360, 290, 140, 40), true, b => { send++; Log("send mouse"); b.Text = "Send " + send; });
        window.Shown += (s, e) => ReportReady(window);
        Application.Run(window);
    }
}
'@

[Fixture]::Run($Log, $Title, $Kind)
