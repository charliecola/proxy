using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Forms;

[assembly: AssemblyTitle("代理")]
[assembly: AssemblyProduct("代理")]
[assembly: AssemblyVersion(ProxyDesk.AppInfo.Version + ".0")]
[assembly: AssemblyFileVersion(ProxyDesk.AppInfo.Version + ".0")]
[assembly: AssemblyInformationalVersion(ProxyDesk.AppInfo.Version)]

namespace ProxyDesk {
    public sealed class Profile {
        public string Id { get; set; }
        public string Name { get; set; }
        public string BaseUrl { get; set; }
        public string Key { get; set; }
        public string Model { get; set; }
        public string Protocol { get; set; }
        public string Reasoning { get; set; }
        public bool ForceModel { get; set; }
        public string ProxyUrl { get; set; }
        public List<string> Models { get; set; }
        public Profile() {
            Id = Guid.NewGuid().ToString("N"); Name = "新中转"; BaseUrl = "https://api.xingchiapi.com/v1";
            Key = ""; Model = "gpt-6.1-sol"; Protocol = "responses"; Reasoning = "high";
            ForceModel = true; ProxyUrl = ""; Models = new List<string>();
        }
        public override string ToString() { return Name; }
    }
    public sealed class Settings {
        public List<Profile> Profiles { get; set; }
        public string SelectedId { get; set; }
        public int Port { get; set; }
        public bool Lan { get; set; }
        public bool DarkMode { get; set; }
        public Settings() { Profiles = new List<Profile>(); Port = 18765; Lan = true; }
    }
    public static class Store {
        public static readonly string Root = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "XingchiProxy");
        private static readonly string FileName = Path.Combine(Root, "desktop-settings.json");
        public static JavaScriptSerializer Json() { return new JavaScriptSerializer { MaxJsonLength = 4 * 1024 * 1024 }; }
        private static string ReadLegacyKey(string value) {
            if (String.IsNullOrEmpty(value)) return "";
            byte[] bytes = ProtectedData.Unprotect(Convert.FromBase64String(value), null, DataProtectionScope.CurrentUser);
            try { return Encoding.UTF8.GetString(bytes); } finally { Array.Clear(bytes, 0, bytes.Length); }
        }
        public static Settings Load() {
            long payloadLength;
            string embedded = PortableFile.Read(PortableFile.SourcePath, out payloadLength);
            if (embedded != null) return Validate(Json().Deserialize<Settings>(embedded));
            if (System.IO.File.Exists(FileName)) {
                var settings = Validate(Json().Deserialize<Settings>(System.IO.File.ReadAllText(FileName, Encoding.UTF8)));
                foreach (var migratedProfile in settings.Profiles) migratedProfile.Key = ReadLegacyKey(migratedProfile.Key);
                return settings;
            }
            var initial = new Settings(); var profile = new Profile { Name = "星驰" };
            string legacy = Path.Combine(Root, "upstream-key.dpapi");
            if (System.IO.File.Exists(legacy)) {
                string text = System.IO.File.ReadAllText(legacy, Encoding.UTF8).Trim().Trim('\uFEFF');
                byte[] bytes = new byte[text.Length / 2];
                for (int i = 0; i < bytes.Length; i++) bytes[i] = Convert.ToByte(text.Substring(i * 2, 2), 16);
                byte[] raw = ProtectedData.Unprotect(bytes, null, DataProtectionScope.CurrentUser);
                try { profile.Key = Encoding.Unicode.GetString(raw); } finally { Array.Clear(raw, 0, raw.Length); }
            }
            initial.Profiles.Add(profile); initial.SelectedId = profile.Id; return initial;
        }
        private static Settings Validate(Settings settings) {
            if (settings == null || settings.Profiles == null || settings.Profiles.Count == 0) throw new InvalidDataException("保存的配置内容不完整。");
            return settings;
        }
        public static void Save(Settings settings) { PortableFile.Save(Json().Serialize(Validate(settings))); }
        public static void SaveTheme(bool dark) { Settings saved = Load(); saved.DarkMode = dark; Save(saved); }
    }
    public static class RuntimeFiles {
        public static string Prepare() {
            var assembly = Assembly.GetExecutingAssembly(); string version;
            using (Stream source = assembly.GetManifestResourceStream("service.cjs")) using (var hash = SHA256.Create())
                version = BitConverter.ToString(hash.ComputeHash(source)).Replace("-", "").Substring(0, 16).ToLowerInvariant();
            string dir = Path.Combine(Store.Root, "desktop-runtime", version); Directory.CreateDirectory(dir);
            Extract("node.exe.gz", Path.Combine(dir, "node.exe"), true);
            Extract("service.cjs", Path.Combine(dir, "service.cjs"), false);
            Extract("THIRD-PARTY-NOTICES.txt", Path.Combine(dir, "THIRD-PARTY-NOTICES.txt"), false);
            return dir;
        }
        private static void Extract(string resource, string destination, bool compressed) {
            if (System.IO.File.Exists(destination)) return;
            string temp = destination + "." + Guid.NewGuid().ToString("N") + ".tmp";
            try {
                using (Stream input = Assembly.GetExecutingAssembly().GetManifestResourceStream(resource))
                using (var output = System.IO.File.Create(temp)) {
                    if (compressed) { using (var zip = new GZipStream(input, CompressionMode.Decompress)) zip.CopyTo(output); }
                    else input.CopyTo(output);
                }
                if (!System.IO.File.Exists(destination)) System.IO.File.Move(temp, destination);
            } finally { if (System.IO.File.Exists(temp)) System.IO.File.Delete(temp); }
        }
    }
    public sealed class Bridge : IDisposable {
        private Process process;
        private StreamWriter input;
        private int nextId;
        private readonly object gate = new object();
        private readonly Dictionary<int, TaskCompletionSource<Dictionary<string, object>>> pending = new Dictionary<int, TaskCompletionSource<Dictionary<string, object>>>();
        private readonly TaskCompletionSource<bool> ready = new TaskCompletionSource<bool>();
        private bool closing;
        public event Action<Dictionary<string, object>> Received;
        public async Task StartAsync() {
            string directory = await Task.Run(() => RuntimeFiles.Prepare());
            if (closing) throw new ObjectDisposedException("Bridge");
            var info = new ProcessStartInfo(Path.Combine(directory, "node.exe"), "\"" + Path.Combine(directory, "service.cjs") + "\"") {
                UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = directory,
                RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
                StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8
            };
            process = new Process { StartInfo = info, EnableRaisingEvents = true };
            process.OutputDataReceived += (s, e) => { if (e.Data != null) OnLine(e.Data); };
            process.ErrorDataReceived += (s, e) => { };
            process.Exited += (s, e) => FailAll("代理服务已退出，请重新打开软件。");
            process.Start();
            input = new StreamWriter(process.StandardInput.BaseStream, new UTF8Encoding(false));
            input.AutoFlush = true;
            process.BeginOutputReadLine(); process.BeginErrorReadLine();
            Task winner = await Task.WhenAny(ready.Task, Task.Delay(15000));
            if (winner != ready.Task) throw new InvalidOperationException("代理服务启动超时。");
            await ready.Task;
        }
        private void OnLine(string line) {
            try {
                var value = Store.Json().Deserialize<Dictionary<string, object>>(line);
                object eventName;
                if (value.TryGetValue("event", out eventName)) {
                    if ((string)eventName == "ready") ready.TrySetResult(true);
                    var handler = Received; if (handler != null) handler(value);
                    return;
                }
                int id = Convert.ToInt32(value["id"]);
                TaskCompletionSource<Dictionary<string, object>> source;
                lock (gate) { if (!pending.TryGetValue(id, out source)) return; pending.Remove(id); }
                if (Convert.ToBoolean(value["ok"])) source.TrySetResult((Dictionary<string, object>)value["result"]);
                else source.TrySetException(new InvalidOperationException(Convert.ToString(value["error"])));
            } catch { FailAll("代理控制通道数据异常。"); }
        }
        public Task<Dictionary<string, object>> Send(string operation, object config) {
            var source = new TaskCompletionSource<Dictionary<string, object>>(TaskCreationOptions.RunContinuationsAsynchronously);
            int id;
            lock (gate) {
                if (closing || process == null || process.HasExited) { source.SetException(new InvalidOperationException("代理服务不可用，请重新打开软件。")); return source.Task; }
                id = ++nextId; pending[id] = source;
                try {
                    string line = Store.Json().Serialize(new { id = id, op = operation, config = config });
                    input.WriteLine(line);
                } catch { pending.Remove(id); source.TrySetException(new IOException("无法发送控制命令。")); }
            }
            return AwaitReply(source, id, operation == "probe" ? 100000 : 26000);
        }
        private async Task<Dictionary<string, object>> AwaitReply(TaskCompletionSource<Dictionary<string, object>> source, int id, int timeout) {
            if (await Task.WhenAny(source.Task, Task.Delay(timeout)) != source.Task) {
                lock (gate) { pending.Remove(id); }
                throw new IOException("代理服务未按时响应，请重新打开软件后重试。");
            }
            return await source.Task;
        }
        private void FailAll(string text) {
            ready.TrySetException(new InvalidOperationException(text));
            lock (gate) { foreach (var source in pending.Values) source.TrySetException(new IOException(text)); pending.Clear(); }
            if (!closing) { var handler = Received; if (handler != null) handler(new Dictionary<string, object> { { "event", "fatal" }, { "message", text } }); }
        }
        public void Dispose() {
            closing = true;
            if (process == null) return;
            try {
                if (!process.HasExited) { if (input != null) input.Close(); if (!process.WaitForExit(2000)) process.Kill(); }
            } catch { }
            process.Dispose();
        }
    }
    public sealed partial class MainForm : AntdUI.BorderlessForm {
        private const string ProbePrompt = "上海今天天气怎么样？请用中文简短回答；如果无法获取实时天气，请明确说明，不要编造。";
        private Color ink { get { return Palette.Ink; } }
        private Color muted { get { return Palette.Muted; } }
        private Color accent { get { return Palette.Accent; } }
        private readonly Settings settings;
        private readonly Bridge bridge = new Bridge();
        private readonly AntdUI.Select profiles = new AntdUI.Select(), models = new AntdUI.Select(), protocol = new AntdUI.Select(), reasoning = new AntdUI.Select(), network = new AntdUI.Select();
        private readonly AntdUI.Input profileName = new AntdUI.Input(), url = new AntdUI.Input(), key = new AntdUI.Input(), proxyUrl = new AntdUI.Input();
        private readonly AntdUI.Switch forceModel = new AntdUI.Switch(), forceReasoning = new AntdUI.Switch(), lan = new AntdUI.Switch();
        private readonly AntdUI.Label modelRule = new AntdUI.Label(), reasoningRule = new AntdUI.Label();
        private readonly AntdUI.InputNumber port = new AntdUI.InputNumber();
        private readonly AntdUI.Label detail = new AntdUI.Label(), ip = new AntdUI.Label(), count = new AntdUI.Label(), localAddress = new AntdUI.Label(), lanAddress = new AntdUI.Label();
        private readonly AntdUI.Tag state = new AntdUI.Tag();
        private readonly AntdUI.Button toggle = new AntdUI.Button(), saveOnly = new AntdUI.Button(), applyOnly = new AntdUI.Button(), fetchModels = new AntdUI.Button(), fetchIp = new AntdUI.Button(), probeButton = new AntdUI.Button(), add = new AntdUI.Button(), remove = new AntdUI.Button();
        private readonly AntdUI.Button themeButton = new AntdUI.Button(), clearLogs = new AntdUI.Button();
        private readonly Dictionary<AntdUI.Button, string> iconTemplates = new Dictionary<AntdUI.Button, string>();
        private readonly AntdUI.Input logs = new AntdUI.Input();
        private readonly NotifyIcon tray = new NotifyIcon();
        private bool loading, ready, running, busy, quitting;
        private bool themeChanging;
        private ThemeReveal themeReveal;
        private string editingId, appliedModel = "";
        private DialogOverlay resultOverlay;
        private AntdUI.Button resultClose;
        private AntdUI.Input resultText, resultRaw, resultRequest;
        private AntdUI.Tabs resultTabs;
        private AntdUI.Label resultStatus;
        private string localValue = "", lanValue = "";
        public MainForm(Settings loaded) : this(loaded, false) { }
        public MainForm(Settings loaded, bool autoStart, bool testStream = false, string updateReadyEvent = null) {
            settings = loaded;
            SuspendLayout();
            Palette.Configure(settings.DarkMode); Text = "代理"; ClientSize = new Size(1120, 900); MinimumSize = new Size(1024, 620);
            StartPosition = FormStartPosition.CenterScreen; BackColor = Palette.Canvas; ForeColor = ink;
            Font = new Font("Microsoft YaHei UI", 10F); AutoScaleDimensions = new SizeF(96F, 96F); AutoScaleMode = AutoScaleMode.Dpi;
            AutoHandDpi = false; DoubleBuffered = true; Resizable = true; UseDwm = true; Radius = 12;
            Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
            Build(); ReloadProfiles(settings.SelectedId); ApplyTheme(); ResumeLayout(true);
            bridge.Received += OnEvent;
            Shown += async (s, e) => {
                try {
                    if (StartPosition != FormStartPosition.Manual) {
                        Rectangle area = Screen.FromControl(this).WorkingArea;
                        Size = new Size(Math.Min(Width, area.Width - 32), Math.Min(Height, area.Height - 40));
                        Location = new Point(area.Left + (area.Width - Width) / 2, area.Top + (area.Height - Height) / 2);
                    }
                    detail.Text = "正在准备内置运行环境…"; await bridge.StartAsync(); ready = true;
                    detail.Text = "配置已载入，点击启动代理即可使用"; ControlsState();
                    bool started = !autoStart;
                    if (autoStart) await ActionAsync(async () => { Profile value = CaptureProfile(); Save(); await bridge.Send("start", ToConfig(value)); started = true; });
                    if (ready && started) UpdateInstaller.SignalReady(updateReadyEvent);
                    if (testStream && running) probeButton.PerformClick();
                }
                catch (Exception error) { ShowError(error); }
            };
            FormClosing += (s, e) => { if (!quitting) { e.Cancel = true; Hide(); tray.Visible = true; } };
            tray.Icon = Icon; tray.Text = "代理"; tray.Visible = true;
            tray.DoubleClick += (s, e) => ShowMain();
            var menu = new ContextMenuStrip(); menu.Items.Add("打开管理器", null, (s, e) => ShowMain());
            menu.Items.Add("退出并停止代理", null, (s, e) => ExitApp()); tray.ContextMenuStrip = menu;
            ControlsState();
        }
        private void ShowMain() { Show(); WindowState = FormWindowState.Normal; Activate(); }
        private void ExitApp() { quitting = true; if (updateCancellation != null) updateCancellation.Cancel(); tray.Visible = false; bridge.Dispose(); Close(); }
        protected override void Dispose(bool disposing) { if (disposing) { if (themeReveal != null) themeReveal.Dispose(); bridge.Dispose(); tray.Dispose(); } base.Dispose(disposing); }
        [DllImport("user32.dll")] private static extern IntPtr SendMessage(IntPtr handle, int message, IntPtr wParam, IntPtr lParam);
        private void ApplyTheme() {
            ApplyThemeTree(this, Palette.Canvas);
            themeButton.Text = Palette.IsDark ? "日间" : "夜间";
            themeButton.IconSvg = TintIcon(Palette.IsDark ? Palette.SunIcon : Palette.MoonIcon, ink);
            toggle.IconSvg = TintIcon(running ? Palette.StopIcon : Palette.PlayIcon, Color.White);
            if (tray.ContextMenuStrip != null) { tray.ContextMenuStrip.BackColor = Palette.Surface; tray.ContextMenuStrip.ForeColor = ink; }
        }
        private void ApplyThemeTree(Control control, Color background) {
            var card = control as AntdUI.Panel;
            if (card != null) { card.Back = (string)control.Tag == "question" ? Palette.Field : Palette.Surface; card.BorderColor = Palette.Line; control.BackColor = background; background = card.Back.Value; }
            else { if (control is AntdUI.PageHeader) background = Palette.Surface; control.BackColor = background; }
            control.ForeColor = ink;
            var header = control as AntdUI.PageHeader;
            if (header != null) header.DividerColor = Palette.Line;
            var input = control as AntdUI.Input;
            if (input != null) {
                input.BackColor = ReferenceEquals(input, logs) ? Palette.Log : Palette.Field;
                input.ForeColor = ink; input.PlaceholderColor = muted; input.BorderColor = Palette.Line; input.BorderHover = accent; input.BorderActive = accent;
            }
            var label = control as AntdUI.Label;
            if (label != null) {
                string role = control.Tag as string;
                label.ForeColor = role == "success" ? Palette.Success : role == "error" ? Palette.Error : role == "muted" || ReferenceEquals(label, detail) ? muted : ink;
            }
            var button = control as AntdUI.Button;
            if (button != null) {
                ButtonStyle style = button.Tag is ButtonStyle ? (ButtonStyle)button.Tag : ButtonStyle.Secondary;
                Color foreground = ApplyButtonStyle(button, style);
                if (button != themeButton && button != toggle && !String.IsNullOrEmpty(button.IconSvg)) {
                    string template; if (!iconTemplates.TryGetValue(button, out template)) { template = button.IconSvg; iconTemplates.Add(button, template); }
                    button.IconSvg = TintIcon(template, foreground);
                }
            }
            var toggleControl = control as AntdUI.Switch;
            if (toggleControl != null) toggleControl.Fill = accent;
            var tabs = control as AntdUI.Tabs;
            if (tabs != null) tabs.Fill = accent;
            foreach (Control child in control.Controls) ApplyThemeTree(child, background);
            control.Invalidate();
        }
        private void FinishThemeChange() {
            themeChanging = false; themeReveal = null;
            try { Store.SaveTheme(settings.DarkMode); } catch (Exception error) { ShowError(error); }
        }
        private static string TintIcon(string svg, Color color) { return svg.Replace("currentColor", ColorTranslator.ToHtml(color)); }
        private void ToggleTheme() {
            if (themeChanging || IsDisposed) return;
            themeChanging = true;
            Bitmap before = null, after = null;
            bool redrawDisabled = false;
            try {
                bool animate = SystemInformation.UIEffectsEnabled && WindowState != FormWindowState.Minimized;
                Point origin = PointToClient(themeButton.PointToScreen(new Point(themeButton.Width / 2, themeButton.Height / 2)));
                if (animate) { before = new Bitmap(Width, Height); DrawToBitmap(before, new Rectangle(Point.Empty, Size)); SendMessage(Handle, 0x000B, IntPtr.Zero, IntPtr.Zero); redrawDisabled = true; }
                settings.DarkMode = !settings.DarkMode; Palette.Configure(settings.DarkMode); ApplyTheme();
                if (animate) {
                    after = new Bitmap(Width, Height); DrawToBitmap(after, new Rectangle(Point.Empty, Size));
                    themeReveal = new ThemeReveal(before, after, origin, FinishThemeChange); before = null; after = null;
                    Controls.Add(themeReveal); themeReveal.BringToFront();
                }
            } catch (Exception error) { ShowError(error); }
            finally {
                if (redrawDisabled) SendMessage(Handle, 0x000B, new IntPtr(1), IntPtr.Zero);
                if (before != null) before.Dispose(); if (after != null) after.Dispose(); Invalidate(true); Update();
                if (themeReveal != null) themeReveal.Start(); else FinishThemeChange();
            }
        }
        private AntdUI.Label Caption(Control parent, string text, int x, int y, int width, bool bold = false) {
            var label = new AntdUI.Label { Text = text, Location = new Point(x, y), Size = new Size(width, 22), ForeColor = muted, BackColor = Palette.Surface, Tag = bold ? "ink" : "muted", AutoEllipsis = true, TextAlign = ContentAlignment.MiddleLeft, TextMultiLine = false };
            if (bold) { label.Font = new Font(Font.FontFamily, 12F, FontStyle.Bold); label.ForeColor = ink; label.Height = 26; }
            parent.Controls.Add(label); return label;
        }
        private AntdUI.Panel Card(int width, int height) {
            return new AntdUI.Panel { Size = new Size(width, height), Dock = DockStyle.Fill, Margin = Padding.Empty, Back = Palette.Surface, BackColor = Palette.Canvas, Radius = 12, BorderWidth = 1, BorderColor = Palette.Line };
        }
        private void Place(Control parent, Control control, int x, int y, int width, int height) {
            var label = control as AntdUI.Label; if (label != null) { label.AutoSize = false; label.AutoSizeMode = AntdUI.TAutoSize.None; }
            control.Bounds = new Rectangle(x, y, width, height); parent.Controls.Add(control);
        }
        private AntdUI.Input Field(Control parent, AntdUI.Input control, string name, int x, int y, int width, int height) {
            control.AccessibleName = name; control.Radius = 10; control.WaveSize = 2; control.AutoSize = false; control.AutoSizeMode = AntdUI.TAutoSize.None;
            control.BackColor = Palette.Field; control.BorderColor = Palette.Line; control.BorderActive = accent; control.BorderHover = accent;
            control.ForeColor = ink; control.PlaceholderColor = muted; control.PaddingLR = 10; control.SetTextSelectionEnd = true;
            var select = control as AntdUI.Select;
            if (select != null) { select.MaxCount = 7; select.ListAutoWidth = false; select.DropDownRadius = 12; select.DropDownPadding = new Size(14, 9); select.DropDownArrow = false; select.WheelModifyEnabled = false; select.DropDownTextAlign = AntdUI.TAlign.Left; }
            Place(parent, control, x, y, width, height); control.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right; return control;
        }
        private TableLayoutPanel Row(Control parent, int x, int y, int width, int height, params ColumnStyle[] columns) {
            var row = new TableLayoutPanel { ColumnCount = columns.Length, RowCount = 1, Margin = Padding.Empty, Padding = Padding.Empty, BackColor = Color.Transparent };
            row.RowStyles.Add(new RowStyle(SizeType.Percent, 100)); foreach (var column in columns) row.ColumnStyles.Add(column);
            Place(parent, row, x, y, width, height); row.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right; return row;
        }
        private Panel Cell(TableLayoutPanel row, int column, int width, int gap) {
            var panel = new Panel { Size = new Size(width, row.Height), Dock = DockStyle.Fill, Margin = new Padding(0, 0, gap, 0), BackColor = Palette.Surface };
            row.Controls.Add(panel, column, 0); return panel;
        }
        private enum ButtonStyle { Primary, Secondary, Text }
        private Color ApplyButtonStyle(AntdUI.Button button, ButtonStyle style) {
            bool primary = style == ButtonStyle.Primary, text = style == ButtonStyle.Text;
            Color foreground = primary ? Color.White : text ? accent : ink;
            button.Type = primary ? AntdUI.TTypeMini.Primary : AntdUI.TTypeMini.Default;
            button.Ghost = text; button.BorderWidth = style == ButtonStyle.Secondary ? 1 : 0;
            button.DefaultBorderColor = Palette.Line; button.DefaultBack = Palette.Surface;
            button.ForeColor = foreground; button.ForeHover = foreground; button.ForeActive = foreground;
            button.BackHover = primary ? (Color?)null : Palette.Hover; button.BackActive = primary ? (Color?)null : Palette.Pressed;
            return foreground;
        }
        private void StyleButton(AntdUI.Button button, string text, ButtonStyle style = ButtonStyle.Secondary) {
            button.Text = text; button.Font = Font; button.Cursor = Cursors.Hand; button.Radius = 10; button.WaveSize = 2;
            button.IconSize = new Size(16, 16); button.IconRatio = 1F; button.IconGap = 0.25F; button.TextCenterHasIcon = false;
            button.Tag = style; ApplyButtonStyle(button, style);
        }
        private void Build() {
            var header = new AntdUI.PageHeader { Dock = DockStyle.Top, Size = new Size(1120, 50), Text = "代理", SubText = "AI API 管理", ShowButton = true, ShowIcon = true, Icon = Icon.ToBitmap(), BackColor = Palette.Surface, DividerShow = true, DividerColor = Palette.Line, Padding = new Padding(18, 0, 0, 0), Font = new Font(Font.FontFamily, 11F, FontStyle.Bold) };
            StyleButton(themeButton, "夜间"); themeButton.AccessibleName = "切换日间或夜间主题";
            Place(header, themeButton, 834, 7, 116, 36); themeButton.Anchor = AnchorStyles.Top | AnchorStyles.Right;
            themeButton.Click += (s, e) => ToggleTheme();
            StyleButton(aboutButton, "v" + AppInfo.Version + " · 关于", ButtonStyle.Text);
            aboutButton.AccessibleName = "关于代理与检查更新";
            Place(header, aboutButton, 674, 7, 150, 36); aboutButton.Anchor = AnchorStyles.Top | AnchorStyles.Right;
            aboutButton.Click += (s, e) => OpenAbout();
            var scroller = new Panel { Size = new Size(1120, 850), Dock = DockStyle.Fill, AutoScroll = true, BackColor = Palette.Canvas };
            Controls.Add(scroller); Controls.Add(header);
            var page = new TableLayoutPanel { Size = new Size(1120, 850), Dock = DockStyle.Top, AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink, ColumnCount = 1, RowCount = 10, Padding = new Padding(20), Margin = Padding.Empty, BackColor = Palette.Canvas };
            page.SuspendLayout(); page.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            foreach (int height in new int[] { 174, 12, 300, 12, 42, 12, 40, 188, 8, 22 }) page.RowStyles.Add(new RowStyle(SizeType.Absolute, height));
            scroller.Controls.Add(page);
            var access = Card(1080, 174); page.Controls.Add(access, 0, 0);
            Caption(access, "连接地址", 24, 14, 140, true);
            detail.Text = "正在加载…"; detail.ForeColor = muted; detail.AutoEllipsis = true; detail.TextMultiLine = false; Place(access, detail, 168, 16, 650, 24); detail.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right;
            state.Text = "已停止"; state.Type = AntdUI.TTypeMini.Default; state.Radius = 7; state.BorderWidth = 0; Place(access, state, 932, 12, 124, 32); state.Anchor = AnchorStyles.Top | AnchorStyles.Right;
            var addresses = Row(access, 20, 52, 1040, 36, new ColumnStyle(SizeType.Percent, 48), new ColumnStyle(SizeType.Percent, 52));
            var localCell = Cell(addresses, 0, 479, 20); var lanCell = Cell(addresses, 1, 541, 0);
            Caption(localCell, "本机", 4, 7, 44); localAddress.Text = "启动后显示"; localAddress.TextAlign = ContentAlignment.MiddleLeft; localAddress.AutoEllipsis = true; localAddress.TextMultiLine = false; localAddress.Font = new Font("Consolas", 10F);
            Place(localCell, localAddress, 52, 0, localCell.Width - 138, 36); localAddress.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right;
            Caption(lanCell, "局域网", 4, 7, 58); lanAddress.Text = "启动后显示"; lanAddress.TextAlign = ContentAlignment.MiddleLeft; lanAddress.AutoEllipsis = true; lanAddress.TextMultiLine = false; lanAddress.Font = new Font("Consolas", 10F);
            Place(lanCell, lanAddress, 68, 0, lanCell.Width - 154, 36); lanAddress.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right;
            var copyLocal = new AntdUI.Button(); StyleButton(copyLocal, "复制"); copyLocal.IconSvg = Palette.CopyIcon; copyLocal.AccessibleName = "复制本机地址";
            Place(localCell, copyLocal, localCell.Width - 80, 0, 80, 36); copyLocal.Anchor = AnchorStyles.Top | AnchorStyles.Right; copyLocal.Click += (s, e) => Copy(localValue);
            var copyLan = new AntdUI.Button(); StyleButton(copyLan, "复制"); copyLan.IconSvg = Palette.CopyIcon; copyLan.AccessibleName = "复制局域网地址";
            Place(lanCell, copyLan, lanCell.Width - 80, 0, 80, 36); copyLan.Anchor = AnchorStyles.Top | AnchorStyles.Right; copyLan.Click += (s, e) => Copy(lanValue);

            var connectionRow = Row(access, 20, 104, 1040, 58, new ColumnStyle(SizeType.Absolute, 144), new ColumnStyle(SizeType.Percent, 100), new ColumnStyle(SizeType.Absolute, 104), new ColumnStyle(SizeType.Absolute, 160), new ColumnStyle(SizeType.Absolute, 240));
            var connectionCell = Cell(connectionRow, 0, 132, 12); Caption(connectionCell, "连接方式", 4, 0, 124); network.List = true; network.Items.AddRange(new object[] { "直连", "HTTP 代理" }); Field(connectionCell, network, "连接方式", 0, 22, 132, 36);
            var proxyCell = Cell(connectionRow, 1, 380, 12); Caption(proxyCell, "HTTP 代理地址", 4, 0, 240); Field(proxyCell, proxyUrl, "HTTP 代理地址", 0, 22, 380, 36);
            var portCell = Cell(connectionRow, 2, 92, 12); Caption(portCell, "端口", 4, 0, 84); port.Minimum = 1024; port.Maximum = 65535; port.DecimalPlaces = 0; port.WheelModifyEnabled = false; port.AlwaysShowControl = false; Field(portCell, port, "监听端口", 0, 22, 92, 36);
            var lanCellSetting = Cell(connectionRow, 3, 148, 12); Caption(lanCellSetting, "局域网 / 所有 IP", 4, 0, 140); lan.AccessibleName = "允许局域网和所有 IP 访问"; lan.Fill = accent; Place(lanCellSetting, lan, 4, 27, 48, 26);
            var ipCell = Cell(connectionRow, 4, 240, 0); Caption(ipCell, "出口 IP", 4, 0, 130); StyleButton(fetchIp, "查询"); fetchIp.IconSvg = Palette.SearchIcon; Place(ipCell, fetchIp, 158, 22, 78, 36); fetchIp.Anchor = AnchorStyles.Top | AnchorStyles.Right;
            ip.Text = "尚未查询"; ip.ForeColor = ink; ip.AutoEllipsis = true; ip.TextMultiLine = false; Place(ipCell, ip, 4, 26, 150, 28); ip.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right;
            network.SelectedIndexChanged += (s, e) => { proxyUrl.Enabled = network.SelectedIndex == 1; if (!loading) ip.Text = "线路已变更，请重新查询"; };

            var config = Card(1080, 300); page.Controls.Add(config, 0, 2);
            Caption(config, "中转配置", 24, 16, 130, true);
            var profileRow = Row(config, 160, 10, 900, 38, new ColumnStyle(SizeType.Percent, 100), new ColumnStyle(SizeType.Absolute, 84), new ColumnStyle(SizeType.Absolute, 72));
            var profileCell = Cell(profileRow, 0, 732, 12); profiles.List = true; Field(profileCell, profiles, "中转配置", 0, 0, 732, 38);
            StyleButton(add, "新增"); add.IconSvg = Palette.PlusIcon; add.Dock = DockStyle.Fill; add.Margin = new Padding(0, 0, 8, 0); profileRow.Controls.Add(add, 1, 0);
            StyleButton(remove, "删除"); remove.Dock = DockStyle.Fill; remove.Margin = Padding.Empty; profileRow.Controls.Add(remove, 2, 0);
            var nameRow = Row(config, 20, 58, 1040, 62, new ColumnStyle(SizeType.Percent, 22), new ColumnStyle(SizeType.Percent, 31), new ColumnStyle(SizeType.Percent, 47));
            var nameCell = Cell(nameRow, 0, 216, 12); Caption(nameCell, "名称", 4, 0, 120); Field(nameCell, profileName, "配置名称", 0, 22, 216, 40);
            var protocolCell = Cell(nameRow, 1, 310, 12); Caption(protocolCell, "上游接口", 4, 0, 180); protocol.List = true;
            protocol.Items.AddRange(new object[] { "Responses", "Chat Completions" }); Field(protocolCell, protocol, "上游接口", 0, 22, 310, 40);
            var urlCell = Cell(nameRow, 2, 490, 0); Caption(urlCell, "API 地址", 4, 0, 180); Field(urlCell, url, "API 地址", 0, 22, 490, 40);
            Caption(config, "上游密钥", 24, 130, 140); key.UseSystemPasswordChar = false; key.PlaceholderText = "直接填写密钥；上游免密钥时可留空"; Field(config, key, "上游密钥", 20, 152, 1040, 40);
            var overrides = Row(config, 20, 204, 1040, 80, new ColumnStyle(SizeType.Percent, 67), new ColumnStyle(SizeType.Percent, 33));
            var modelOptions = Cell(overrides, 0, 680, 16); var reasoningOptions = Cell(overrides, 1, 344, 0);
            Caption(modelOptions, "覆盖模型", 4, 2, 100);
            forceModel.AccessibleName = "覆盖客户端请求的模型"; forceModel.Fill = accent; Place(modelOptions, forceModel, 628, 0, 48, 26); forceModel.Anchor = AnchorStyles.Top | AnchorStyles.Right;
            models.List = false; models.PlaceholderText = "选择或输入目标模型";
            var modelRow = Row(modelOptions, 0, 36, 680, 42, new ColumnStyle(SizeType.Percent, 100), new ColumnStyle(SizeType.Absolute, 144));
            var modelCell = Cell(modelRow, 0, 524, 12); Field(modelCell, models, "目标模型", 0, 0, 524, 42);
            StyleButton(fetchModels, "拉取远端模型"); fetchModels.IconSvg = Palette.DownloadIcon; fetchModels.Dock = DockStyle.Fill; fetchModels.Margin = Padding.Empty; modelRow.Controls.Add(fetchModels, 1, 0);
            Caption(reasoningOptions, "覆盖推理强度", 4, 2, 120);
            forceReasoning.AccessibleName = "覆盖客户端请求的推理强度"; forceReasoning.Fill = accent; Place(reasoningOptions, forceReasoning, 292, 0, 48, 26); forceReasoning.Anchor = AnchorStyles.Top | AnchorStyles.Right;
            reasoning.List = true; reasoning.Items.AddRange(new object[] { "none", "minimal", "low", "medium", "high", "xhigh", "max" }); Field(reasoningOptions, reasoning, "目标推理强度", 0, 36, 344, 42);
            foreach (var item in new[] { new { Parent = modelOptions, Label = modelRule }, new { Parent = reasoningOptions, Label = reasoningRule } }) {
                item.Label.Font = new Font(Font.FontFamily, 8.5F); item.Label.ForeColor = muted; item.Label.TextMultiLine = false; item.Label.AutoEllipsis = true; item.Label.TextAlign = ContentAlignment.MiddleRight; item.Label.Tag = "muted";
                int left = item.Label == modelRule ? 110 : 124; Place(item.Parent, item.Label, left, 2, item.Parent.Width - left - 62, 22); item.Label.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right;
            }
            forceModel.CheckedChanged += (s, e) => ControlsState(); forceReasoning.CheckedChanged += (s, e) => ControlsState();

            var actions = new Panel { Dock = DockStyle.Fill, Margin = Padding.Empty, Size = new Size(1080, 42) }; page.Controls.Add(actions, 0, 4);
            StyleButton(toggle, "启动代理", ButtonStyle.Primary); toggle.IconSvg = Palette.PlayIcon; Place(actions, toggle, 0, 0, 152, 42);
            StyleButton(saveOnly, "仅保存"); saveOnly.IconSvg = Palette.SaveIcon; Place(actions, saveOnly, 162, 0, 128, 42);
            StyleButton(applyOnly, "应用"); applyOnly.IconSvg = Palette.CheckIcon; Place(actions, applyOnly, 300, 0, 112, 42);
            StyleButton(probeButton, "测试流式回复"); probeButton.IconSvg = Palette.ChatIcon; Place(actions, probeButton, 422, 0, 164, 42);
            var logHeader = new Panel { Dock = DockStyle.Fill, Margin = Padding.Empty, Size = new Size(1080, 40) }; page.Controls.Add(logHeader, 0, 6);
            Caption(logHeader, "运行日志", 2, 8, 100, true);
            count.Text = "请求 0  ·  活跃 0"; count.TextAlign = ContentAlignment.MiddleRight; count.ForeColor = muted; count.Tag = "muted"; count.AutoEllipsis = true; count.TextMultiLine = false; Place(logHeader, count, 652, 4, 292, 32); count.Anchor = AnchorStyles.Top | AnchorStyles.Right;
            StyleButton(clearLogs, "清理日志"); clearLogs.IconSvg = Palette.ClearIcon; Place(logHeader, clearLogs, 956, 2, 124, 36); clearLogs.Anchor = AnchorStyles.Top | AnchorStyles.Right; clearLogs.Click += (s, e) => logs.Clear();
            logs.ReadOnly = true; logs.Multiline = true; logs.AutoScroll = true; logs.BackColor = Palette.Log; logs.BorderWidth = 0; logs.Radius = 10; logs.PaddingLR = 10; logs.WaveSize = 0; logs.Font = new Font(Font.FontFamily, 10F); logs.ForeColor = ink; logs.Dock = DockStyle.Fill; logs.Margin = Padding.Empty; page.Controls.Add(logs, 0, 7);
            var footer = new AntdUI.Label { Text = "客户端 API Key 留空  ·  关闭窗口后留在托盘", ForeColor = muted, Tag = "muted", Font = new Font(Font.FontFamily, 8.5F), Dock = DockStyle.Fill, TextAlign = ContentAlignment.MiddleLeft, Margin = Padding.Empty, AutoEllipsis = true, TextMultiLine = false }; page.Controls.Add(footer, 0, 9);

            profiles.SelectedIndexChanged += (s, e) => { if (!loading && profiles.SelectedValue is Profile) LoadProfile((Profile)profiles.SelectedValue); };
            add.Click += (s, e) => {
                var value = new Profile { Name = "新中转 " + (settings.Profiles.Count + 1) }; settings.Profiles.Add(value);
                ReloadProfiles(value.Id); profileName.Focus(); profileName.SelectAll();
            };
            remove.Click += (s, e) => {
                Profile value = Current(); if (value == null || settings.Profiles.Count < 2) return;
                if (MessageBox.Show(this, "删除配置“" + value.Name + "”？", "删除配置", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
                settings.Profiles.Remove(value); ReloadProfiles(settings.Profiles[0].Id); Store.Save(settings);
            };
            toggle.Click += async (s, e) => await ActionAsync(async () => {
                if (running) await bridge.Send("stop", null);
                else { Profile value = CaptureProfile(); Save(); await bridge.Send("start", ToConfig(value)); }
            });
            saveOnly.Click += (s, e) => {
                if (busy) return;
                try {
                    CaptureProfile(); Save();
                    AddLog(running ? "配置已保存；点击“应用”或下次启动代理时生效。" : "配置已保存，下次启动代理时生效。");
                } catch (Exception error) { ShowError(error); }
            };
            applyOnly.Click += async (s, e) => await ActionAsync(async () => {
                Profile value = CaptureProfile(); Save();
                AddLog("配置已保存，正在应用…");
                await bridge.Send("start", ToConfig(value));
                AddLog("当前配置已保存并应用。");
            });
            fetchModels.Click += async (s, e) => await ActionAsync(async () => {
                Profile value = CaptureProfile(); fetchModels.Loading = true;
                var result = await bridge.Send("models", ToConfig(value));
                value.Models = ((System.Collections.IEnumerable)result["models"]).Cast<string>().ToList();
                string selected = value.Model;
                models.SuspendLayout();
                try {
                    models.Items.Clear(); models.Items.AddRange(value.Models.Cast<object>().ToArray());
                    models.SelectedIndex = models.Items.IndexOf(selected);
                    if (models.SelectedIndex < 0) models.Text = selected;
                    models.SelectionStart = models.Text.Length; models.SelectionLength = 0;
                } finally { models.ResumeLayout(); }
                Save(); AddLog("已从远端拉取 " + value.Models.Count + " 个模型。");
            });
            fetchIp.Click += async (s, e) => await ActionAsync(async () => {
                Profile value = CaptureProfile(); fetchIp.Loading = true; ip.Text = "正在按所选线路查询…";
                try {
                    var result = await bridge.Send("ip", ToConfig(value));
                    ip.Text = Convert.ToString(result["ip"]) + (String.IsNullOrEmpty(value.ProxyUrl) ? "  ·  直连" : "  ·  HTTP 代理") + "  ·  " + DateTime.Now.ToString("HH:mm:ss");
                } catch { ip.Text = "查询失败，请检查线路后重试"; throw; }
            });
            probeButton.Click += async (s, e) => await ActionAsync(async () => {
                OpenResult();
                AddLog("流式测试问题：" + ProbePrompt);
                try {
                    var result = await bridge.Send("probe", new { prompt = ProbePrompt });
                    if (resultStatus != null && !resultStatus.IsDisposed) { resultStatus.Text = "完成 · 首字 " + result["firstMs"] + " ms · 总耗时 " + result["elapsedMs"] + " ms · 已收到结束标记"; resultStatus.Tag = "success"; resultStatus.ForeColor = Palette.Success; }
                    AddLog("真实请求测试成功：已收到正文和流式结束标记。");
                } catch (Exception error) {
                    if (resultStatus != null && !resultStatus.IsDisposed) { resultStatus.Text = "测试失败：" + error.Message + " · 可查看原始返回"; resultStatus.Tag = "error"; resultStatus.ForeColor = Palette.Error; }
                    if (resultText != null && !resultText.IsDisposed) resultText.AppendText("\r\n\r\n" + error.Message); throw;
                } finally { ResultStart(resultRaw); ResultStart(resultRequest); }
            });
            foreach (Control c in new Control[] { url, proxyUrl }) c.TextChanged += (s, e) => { if (!loading) ip.Text = "线路已变更，请重新查询"; };
            page.ResumeLayout(true);
        }
        private async Task ActionAsync(Func<Task> operation) {
            if (busy || !ready) return;
            busy = true; ControlsState();
            try { await operation(); } catch (Exception error) { ShowError(error); }
            finally { busy = false; fetchModels.Loading = false; fetchIp.Loading = false; ControlsState(); }
        }
        private void ShowError(Exception error) { AddLog(error.Message); detail.Text = error.Message; }
        private void ControlsState() {
            bool enabled = ready && !busy;
            foreach (Control c in new Control[] { toggle, applyOnly, fetchModels, fetchIp, profiles, add, remove, profileName, url, key, models, protocol, network, forceModel, forceReasoning, lan, port }) c.Enabled = enabled;
            saveOnly.Enabled = !busy;
            reasoning.Enabled = enabled && forceReasoning.Checked;
            modelRule.Text = forceModel.Checked ? "替换为下方模型" : "保留客户端值；未传模型时使用下方选择";
            reasoningRule.Text = forceReasoning.Checked ? "替换为下方强度" : "保留客户端值";
            proxyUrl.Enabled = enabled && network.SelectedIndex == 1; remove.Enabled = enabled && settings.Profiles.Count > 1;
            probeButton.Enabled = enabled && running; toggle.Text = running ? "停止代理" : "启动代理"; toggle.IconSvg = TintIcon(running ? Palette.StopIcon : Palette.PlayIcon, Color.White);
            if (!models.Focused) { models.SelectionStart = models.Text.Length; models.SelectionLength = 0; }
        }
        private Profile Current() { return settings.Profiles.FirstOrDefault(p => p.Id == editingId); }
        private void ReloadProfiles(string id) {
            loading = true; profiles.Items.Clear(); profiles.Items.AddRange(settings.Profiles.Cast<object>().ToArray());
            profiles.SelectedValue = settings.Profiles.FirstOrDefault(p => p.Id == id) ?? settings.Profiles[0]; loading = false;
            LoadProfile((Profile)profiles.SelectedValue);
        }
        private void LoadProfile(Profile profile) {
            loading = true; editingId = profile.Id; settings.SelectedId = profile.Id;
            profileName.Text = profile.Name; url.Text = profile.BaseUrl; key.Text = profile.Key ?? "";
            models.Items.Clear(); models.Items.AddRange((profile.Models ?? new List<string>()).Cast<object>().ToArray()); models.Text = profile.Model; models.SelectionStart = models.Text.Length; models.SelectionLength = 0;
            protocol.SelectedIndex = profile.Protocol == "chat" ? 1 : 0;
            forceReasoning.Checked = profile.Reasoning != "follow";
            reasoning.SelectedIndex = reasoning.Items.IndexOf(profile.Reasoning == "follow" ? "high" : profile.Reasoning);
            forceModel.Checked = profile.ForceModel; port.Value = Math.Max(1024, Math.Min(65535, settings.Port)); lan.Checked = settings.Lan;
            network.SelectedIndex = String.IsNullOrEmpty(profile.ProxyUrl) ? 0 : 1;
            proxyUrl.Text = String.IsNullOrEmpty(profile.ProxyUrl) ? "http://127.0.0.1:7890" : profile.ProxyUrl;
            ip.Text = "尚未查询"; loading = false; ControlsState();
        }
        private Profile CaptureProfile() {
            Profile value = Current(); if (value == null) throw new InvalidOperationException("请选择中转配置。");
            Uri parsed;
            if (!Uri.TryCreate(url.Text.Trim(), UriKind.Absolute, out parsed) || (parsed.Scheme != "https" && parsed.Scheme != "http") || !String.IsNullOrEmpty(parsed.UserInfo) || !String.IsNullOrEmpty(parsed.Query) || !String.IsNullOrEmpty(parsed.Fragment)) throw new InvalidOperationException("请填写有效的 API 地址，例如 https://api.xingchiapi.com/v1。");
            if (String.IsNullOrWhiteSpace(profileName.Text) || String.IsNullOrWhiteSpace(models.Text)) throw new InvalidOperationException("名称和模型不能为空。");
            string outbound = network.SelectedIndex == 1 ? proxyUrl.Text.Trim() : "";
            Uri proxy;
            if (outbound.Length > 0 && (!Uri.TryCreate(outbound, UriKind.Absolute, out proxy) || (proxy.Scheme != "http" && proxy.Scheme != "https") || !String.IsNullOrEmpty(proxy.UserInfo) || !String.IsNullOrEmpty(proxy.Query) || !String.IsNullOrEmpty(proxy.Fragment) || proxy.AbsolutePath != "/")) throw new InvalidOperationException("请填写 HTTP 代理地址，例如 http://127.0.0.1:7890，不能包含用户名或密码。");
            if (network.SelectedIndex == 1 && outbound.Length == 0) throw new InvalidOperationException("请填写出站代理地址。");
            Uri previous;
            if (Uri.TryCreate(value.BaseUrl, UriKind.Absolute, out previous) && previous.GetLeftPart(UriPartial.Authority) != parsed.GetLeftPart(UriPartial.Authority) && key.Text.Trim() == value.Key) {
                value.Key = ""; key.Text = ""; key.PlaceholderText = "地址已更换，请填写新密钥";
            }
            value.Name = profileName.Text.Trim(); value.BaseUrl = parsed.GetLeftPart(UriPartial.Path).TrimEnd('/');
            if (parsed.AbsolutePath == "/") value.BaseUrl += "/v1";
            value.Key = key.Text.Trim();
            value.Model = models.Text.Trim(); value.Protocol = protocol.SelectedIndex == 1 ? "chat" : "responses";
            value.Reasoning = forceReasoning.Checked ? Convert.ToString(reasoning.SelectedValue) : "follow";
            value.ForceModel = forceModel.Checked; value.ProxyUrl = outbound;
            settings.SelectedId = value.Id; settings.Port = Decimal.ToInt32(port.Value); settings.Lan = lan.Checked;
            return value;
        }
        private void Save() { Store.Save(settings); profiles.Text = Current().Name; profiles.Invalidate(); }
        public object ToConfig(Profile profile) {
            return new { baseUrl = profile.BaseUrl, apiKey = profile.Key, model = profile.Model, protocol = profile.Protocol, reasoning = profile.Reasoning, forceModel = profile.ForceModel, proxyUrl = profile.ProxyUrl, port = settings.Port, bind = settings.Lan ? "0.0.0.0" : "127.0.0.1" };
        }
        private void OnEvent(Dictionary<string, object> data) {
            if (IsDisposed || Disposing || !IsHandleCreated) return;
            try { BeginInvoke((Action)(() => {
                if (IsDisposed) return;
                string kind = Convert.ToString(data["event"]);
                if (kind == "log") AddLog(Convert.ToString(data["message"]));
                else if (kind == "status") {
                    running = Convert.ToBoolean(data["running"]); appliedModel = Convert.ToString(data["model"]);
                    state.Text = running ? "运行中" : "已停止"; state.Type = running ? AntdUI.TTypeMini.Success : AntdUI.TTypeMini.Default;
                    string modelStatus = Convert.ToBoolean(data["forceModel"]) ? "模型覆盖为 " + appliedModel : "模型保留客户端值";
                    string effort = Convert.ToString(data["reasoning"]);
                    detail.Text = running ? modelStatus + "  ·  " + (effort == "follow" ? "推理强度保留客户端值" : "推理强度覆盖为 " + effort) : "代理已停止";
                    localValue = running ? Convert.ToString(data["local"]) : "";
                    string[] addresses = ((System.Collections.IEnumerable)data["lan"]).Cast<string>().ToArray(); lanValue = running && addresses.Length > 0 ? addresses[0] : "";
                    localAddress.Text = running ? localValue : "启动后显示";
                    lanAddress.Text = running ? (addresses.Length > 0 ? lanValue : "仅允许本机访问 / 暂无局域网地址") : "启动后显示";
                    count.Text = "请求 " + data["total"] + "  ·  活跃 " + data["active"]; ControlsState();
                } else if (kind == "probe_delta" && resultText != null && !resultText.IsDisposed) resultText.AppendText(Convert.ToString(data["text"]));
                else if (kind == "probe_raw" && resultRaw != null && !resultRaw.IsDisposed) resultRaw.AppendText(Convert.ToString(data["text"]));
                else if (kind == "probe_request" && resultRequest != null && !resultRequest.IsDisposed) { resultRequest.Text = Convert.ToString(data["text"]); ResultStart(resultRequest); }
                else if (kind == "fatal") { ready = false; running = false; state.Text = "服务已退出"; state.Type = AntdUI.TTypeMini.Error; detail.Text = Convert.ToString(data["message"]); AddLog(detail.Text); ControlsState(); }
            })); } catch (InvalidOperationException) { }
        }
        private void AddLog(string text) {
            if (logs.IsDisposed) return;
            if (logs.Text.Length > 24000) logs.Text = logs.Text.Substring(logs.Text.Length - 12000);
            logs.AppendText(DateTime.Now.ToString("HH:mm:ss") + "  " + text + "\r\n"); logs.SelectionStart = logs.Text.Length; logs.ScrollToEnd();
        }
        private void Copy(string text) { if (!String.IsNullOrEmpty(text)) { try { Clipboard.SetText(text); AddLog("地址已复制。"); } catch { AddLog("剪贴板正忙，请重试。"); } } }
        private void ResultStart(AntdUI.Input input) { if (input != null && !input.IsDisposed) { input.SelectionStart = 0; input.SelectionLength = 0; input.ScrollLine(0); } }
        private AntdUI.Input ResultPage(string title, bool raw) {
            var page = new AntdUI.TabPage { Text = title, BackColor = Palette.Surface, Padding = new Padding(0, 10, 0, 0) };
            var input = new AntdUI.Input { Multiline = true, ReadOnly = true, Dock = DockStyle.Fill, AutoScroll = true, BackColor = Palette.Field, ForeColor = ink, Radius = 10, BorderColor = Palette.Line, BorderWidth = 1, WaveSize = 0, Font = raw ? new Font("Microsoft YaHei UI", 9F) : Font, MaxLength = 2 * 1024 * 1024, PaddingLR = 12, WordWrap = true };
            page.Controls.Add(input); resultTabs.Pages.Add(page); return input;
        }
        private void CloseResult() {
            if (resultOverlay == null) return;
            var overlay = resultOverlay; resultOverlay = null;
            if (resultClose != null) iconTemplates.Remove(resultClose);
            Controls.Remove(overlay); overlay.Dispose();
            resultText = resultRaw = resultRequest = null; resultStatus = null; resultTabs = null; resultClose = null;
            SelectNextControl(null, true, true, true, true);
        }
        private void OpenResult() {
            CloseResult();
            var backdrop = new Bitmap(ClientSize.Width, ClientSize.Height); DrawToBitmap(backdrop, ClientRectangle);
            resultOverlay = new DialogOverlay(backdrop, CloseResult) { Font = Font, Bounds = ClientRectangle };
            var content = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 6, Margin = Padding.Empty, Padding = Padding.Empty, BackColor = Palette.Surface };
            content.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            foreach (int height in new[] { 36, 12, 88, 12 }) content.RowStyles.Add(new RowStyle(SizeType.Absolute, height));
            content.RowStyles.Add(new RowStyle(SizeType.Percent, 100)); content.RowStyles.Add(new RowStyle(SizeType.Absolute, 34));
            var header = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 2, RowCount = 1, Margin = Padding.Empty };
            header.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100)); header.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 36));
            var title = new AntdUI.Label { Text = "流式测试", Font = new Font(Font.FontFamily, 13F, FontStyle.Bold), Dock = DockStyle.Fill, Margin = Padding.Empty, TextAlign = ContentAlignment.MiddleLeft, TextMultiLine = false };
            resultClose = new AntdUI.Button { Dock = DockStyle.Fill, Margin = Padding.Empty, AccessibleName = "关闭测试结果" };
            StyleButton(resultClose, "", ButtonStyle.Text); resultClose.IconSvg = Palette.CloseIcon; resultClose.Click += (s, e) => CloseResult();
            header.Controls.Add(title, 0, 0); header.Controls.Add(resultClose, 1, 0); content.Controls.Add(header, 0, 0);
            var question = new AntdUI.Panel { Dock = DockStyle.Fill, Margin = Padding.Empty, Padding = new Padding(14, 10, 14, 10), Radius = 10, BorderWidth = 0, Back = Palette.Field, Tag = "question" };
            var questionTitle = new AntdUI.Label { Text = "测试问题", Dock = DockStyle.Top, Height = 20, Font = new Font(Font.FontFamily, 8.5F), Tag = "muted", TextMultiLine = false };
            var hint = new AntdUI.Label { Dock = DockStyle.Fill, Text = ProbePrompt, ForeColor = ink, TextMultiLine = true, TextAlign = ContentAlignment.TopLeft };
            question.Controls.Add(hint); question.Controls.Add(questionTitle); content.Controls.Add(question, 0, 2);
            resultStatus = new AntdUI.Label { Dock = DockStyle.Fill, Margin = new Padding(0, 8, 0, 0), Text = "正在发送真实请求，等待上游返回…", Font = new Font(Font.FontFamily, 9F), ForeColor = muted, Tag = "muted", TextMultiLine = false, AutoEllipsis = true, TextAlign = ContentAlignment.MiddleLeft };
            resultTabs = new AntdUI.Tabs { Dock = DockStyle.Fill, Margin = Padding.Empty, Font = Font, ForeColor = ink, Fill = accent, Gap = 22, ItemSize = 100, BackColor = Palette.Surface };
            resultText = ResultPage("流式回答", false);
            resultRaw = ResultPage("原始返回", true);
            resultRequest = ResultPage("请求详情", true);
            resultTabs.SelectedIndex = 0;
            content.Controls.Add(resultTabs, 0, 4); content.Controls.Add(resultStatus, 0, 5);
            resultOverlay.Dialog.Controls.Add(content); ApplyThemeTree(resultOverlay.Dialog, Palette.Surface); resultOverlay.Dialog.BackColor = Color.Transparent;
            Controls.Add(resultOverlay); resultOverlay.BringToFront(); resultClose.Focus();
        }
    }

    static class Program {
        [DllImport("user32.dll")] private static extern bool SetProcessDPIAware();
        [STAThread] static void Main(string[] args) {
            try {
                if (args.Length == 2 && args[0] == "--install-update") { UpdateInstaller.Run(args[1]); return; }
                if (args.Length == 2 && args[0] == "--updated") { PortableFile.LaunchHost(false, args[1]); return; }
                if (args.Length == 0 || (args.Length == 1 && args[0] == "--test-stream")) { PortableFile.LaunchHost(args.Length == 1); return; }
                if (args.Length < 2 || args[0] != "--portable-host") throw new ArgumentException("请直接打开代理.exe。");
                bool testStream = false; string updateReadyEvent = null;
                for (int i = 2; i < args.Length; i++) {
                    if (args[i] == "--test-stream") testStream = true;
                    else if (args[i] == "--update-ready" && i + 1 < args.Length) updateReadyEvent = args[++i];
                    else throw new ArgumentException("启动参数无效。");
                }
                PortableFile.UseSource(args[1]);
                AppDomain.CurrentDomain.AssemblyResolve += (sender, request) => {
                    if (new AssemblyName(request.Name).Name != "AntdUI") return null;
                    using (var input = Assembly.GetExecutingAssembly().GetManifestResourceStream("AntdUI.dll"))
                    using (var bytes = new MemoryStream()) { input.CopyTo(bytes); return Assembly.Load(bytes.ToArray()); }
                };
                RunApp(testStream, updateReadyEvent);
            } catch (Exception error) { UpdateInstaller.RecordFailure(error); MessageBox.Show(error.Message, "代理未能启动", MessageBoxButtons.OK, MessageBoxIcon.Error); }
        }
        [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
        private static void RunApp(bool testStream, string updateReadyEvent) {
            bool created;
            using (var mutex = new Mutex(true, AppInfo.MutexName, out created)) {
                if (!created) { MessageBox.Show("代理已在运行，请双击任务栏托盘图标打开。", "代理"); return; }
                SetProcessDPIAware(); Application.EnableVisualStyles(); Application.SetCompatibleTextRenderingDefault(false);
                Application.Run(new MainForm(Store.Load(), true, testStream, updateReadyEvent));
            }
        }
    }
}
