using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Windows.Forms;

namespace ProxyDesk {
    internal static class Palette {
        internal static bool IsDark { get; private set; }
        internal static Color Canvas { get { return IsDark ? Color.FromArgb(18, 22, 31) : Color.FromArgb(246, 248, 252); } }
        internal static Color Surface { get { return IsDark ? Color.FromArgb(26, 32, 44) : Color.White; } }
        internal static Color Field { get { return IsDark ? Color.FromArgb(31, 38, 52) : Color.FromArgb(250, 251, 254); } }
        internal static Color Log { get { return IsDark ? Color.FromArgb(21, 27, 38) : Color.FromArgb(237, 241, 248); } }
        internal static Color Ink { get { return IsDark ? Color.FromArgb(232, 236, 245) : Color.FromArgb(29, 36, 51); } }
        internal static Color Muted { get { return IsDark ? Color.FromArgb(153, 166, 190) : Color.FromArgb(113, 125, 147); } }
        internal static Color Accent { get { return IsDark ? Color.FromArgb(140, 151, 255) : Color.FromArgb(79, 90, 221); } }
        internal static Color Line { get { return IsDark ? Color.FromArgb(53, 64, 84) : Color.FromArgb(227, 232, 241); } }
        internal static Color Hover { get { return IsDark ? Color.FromArgb(42, 51, 70) : Color.FromArgb(240, 243, 251); } }
        internal static Color Pressed { get { return IsDark ? Color.FromArgb(51, 61, 83) : Color.FromArgb(230, 235, 247); } }
        internal static Color Success { get { return IsDark ? Color.FromArgb(108, 210, 156) : Color.FromArgb(34, 139, 85); } }
        internal static Color Error { get { return IsDark ? Color.FromArgb(255, 143, 148) : Color.FromArgb(194, 61, 64); } }
        internal static void Configure(bool dark) {
            IsDark = dark;
            AntdUI.Config.Mode = dark ? AntdUI.TMode.Dark : AntdUI.TMode.Light;
            AntdUI.Style.SetPrimary(Accent);
            AntdUI.Config.TextRenderingHighQuality = true;
        }
        internal const string CopyIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='M8 2h12v16h-4v4H4V6h4V2zm2 4h6v10h2V4h-8v2zM6 8v12h8V8H6z'/></svg>";
        internal const string PlusIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='M11 4h2v7h7v2h-7v7h-2v-7H4v-2h7z'/></svg>";
        internal const string DownloadIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='M11 3h2v10l3-3 1.4 1.4L12 17l-5.4-5.6L8 10l3 3V3zM4 16h2v4h12v-4h2v6H4z'/></svg>";
        internal const string PlayIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='M8 4v16l13-8z'/></svg>";
        internal const string StopIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='M11 2h2v10h-2V2zm-5.36 3.64 1.42 1.42a7 7 0 1 0 9.88 0l1.42-1.42a9 9 0 1 1-12.72 0z'/></svg>";
        internal const string SaveIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='M4 3h14l3 3v15H3V3h1zm2 2H5v14h2v-7h10v7h2V7l-2-2v4H6V5zm2 0v2h7V5H8zm1 9v5h6v-5H9z'/></svg>";
        internal const string MoonIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='M20.7 14.4A8.5 8.5 0 0 1 9.6 3.3 9 9 0 1 0 20.7 14.4z'/></svg>";
        internal const string SunIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='M11 1h2v3h-2V1zm0 19h2v3h-2v-3zM1 11h3v2H1v-2zm19 0h3v2h-3v-2zM3.5 4.9l1.4-1.4L7 5.6 5.6 7 3.5 4.9zm13.5 13.5 1.4-1.4 2.1 2.1-1.4 1.4-2.1-2.1zm.0-12.8 2.1-2.1 1.4 1.4L18.4 7 17 5.6zM3.5 19.1 5.6 17 7 18.4l-2.1 2.1-1.4-1.4zM12 6a6 6 0 1 0 0 12 6 6 0 0 0 0-12zm0 2a4 4 0 1 1 0 8 4 4 0 0 1 0-8z'/></svg>";
        internal const string ClearIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='M9 2h6v2h5v2H4V4h5V2zm-3 6h2v12h8V8h2v14H6V8zm4 0h1v9h-1V8zm3 0h1v9h-1V8z'/></svg>";
        internal const string CloseIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='m6.4 5 5.6 5.6L17.6 5 19 6.4 13.4 12l5.6 5.6-1.4 1.4-5.6-5.6L6.4 19 5 17.6l5.6-5.6L5 6.4z'/></svg>";
        internal const string CheckIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='m9 16.2-4.6-4.6L3 13l6 6L21 7l-1.4-1.4z'/></svg>";
        internal const string ChatIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' d='M4 3h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H9l-5 4v-4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zm0 2v12h2v2l2.3-2H20V5H4zm3 4h10v2H7V9zm0 4h7v2H7v-2z'/></svg>";
        internal const string SearchIcon = "<svg viewBox='0 0 24 24'><path fill='currentColor' fill-rule='evenodd' d='M10 2a8 8 0 1 0 4.9 14.3l5.4 5.4 1.4-1.4-5.4-5.4A8 8 0 0 0 10 2zm0 2a6 6 0 1 0 0 12 6 6 0 0 0 0-12z'/></svg>";
    }
    internal sealed class DialogOverlay : UserControl {
        private readonly Bitmap backdrop;
        private readonly Action close;
        private readonly Size preferredSize;
        internal AntdUI.Panel Dialog { get; private set; }
        internal DialogOverlay(Bitmap background, Action onClose, Size? size = null) {
            backdrop = background; close = onClose; preferredSize = size ?? new Size(720, 500);
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.Opaque, true);
            Anchor = AnchorStyles.Top | AnchorStyles.Bottom | AnchorStyles.Left | AnchorStyles.Right; Margin = Padding.Empty; TabStop = false;
            Dialog = new AntdUI.Panel { Radius = 16, Back = Palette.Surface, BackColor = Color.Transparent, BorderColor = Palette.Line, BorderWidth = 1, Padding = new Padding(24), Margin = Padding.Empty };
            Controls.Add(Dialog);
        }
        protected override void OnLayout(LayoutEventArgs e) {
            base.OnLayout(e);
            if (Dialog == null) return;
            int width = Math.Min(preferredSize.Width, Math.Max(1, ClientSize.Width - 48)), height = Math.Min(preferredSize.Height, Math.Max(1, ClientSize.Height - 72));
            Dialog.Bounds = new Rectangle((ClientSize.Width - width) / 2, (ClientSize.Height - height) / 2, width, height);
            Invalidate();
        }
        protected override void OnPaint(PaintEventArgs e) {
            e.Graphics.Clear(Palette.Canvas); e.Graphics.DrawImageUnscaled(backdrop, Point.Empty);
            using (var shade = new SolidBrush(Color.FromArgb(Palette.IsDark ? 150 : 100, 10, 15, 26))) e.Graphics.FillRectangle(shade, ClientRectangle);
            if (Dialog == null) return;
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            for (int spread = 12; spread >= 2; spread -= 2) {
                Rectangle shadow = Dialog.Bounds; shadow.Inflate(spread, spread); shadow.Offset(0, 3);
                using (var path = Rounded(shadow, 16 + spread))
                using (var brush = new SolidBrush(Color.FromArgb(6, Color.Black))) e.Graphics.FillPath(brush, path);
            }
        }
        private static GraphicsPath Rounded(Rectangle rect, int radius) {
            var path = new GraphicsPath(); int diameter = radius * 2;
            path.AddArc(rect.Left, rect.Top, diameter, diameter, 180, 90);
            path.AddArc(rect.Right - diameter, rect.Top, diameter, diameter, 270, 90);
            path.AddArc(rect.Right - diameter, rect.Bottom - diameter, diameter, diameter, 0, 90);
            path.AddArc(rect.Left, rect.Bottom - diameter, diameter, diameter, 90, 90); path.CloseFigure(); return path;
        }
        protected override bool ProcessCmdKey(ref Message msg, Keys keyData) {
            if (keyData == Keys.Escape) { close(); return true; }
            return base.ProcessCmdKey(ref msg, keyData);
        }
        protected override bool ProcessDialogKey(Keys keyData) {
            if (keyData == Keys.Tab || keyData == (Keys.Shift | Keys.Tab)) { SelectNextControl(ActiveControl, keyData == Keys.Tab, true, true, true); return true; }
            return base.ProcessDialogKey(keyData);
        }
        protected override void Dispose(bool disposing) { if (disposing) backdrop.Dispose(); base.Dispose(disposing); }
    }
    internal sealed class ThemeReveal : Control {
        private readonly Bitmap before, after;
        private readonly Point origin;
        private readonly double radius;
        private readonly Timer timer = new Timer { Interval = 15 };
        private readonly Stopwatch elapsed = new Stopwatch();
        private readonly Action completed;
        private bool finished;
        internal ThemeReveal(Bitmap previous, Bitmap next, Point center, Action onCompleted) {
            before = previous; after = next; origin = center; completed = onCompleted;
            double x = Math.Max(center.X, previous.Width - center.X), y = Math.Max(center.Y, previous.Height - center.Y);
            radius = Math.Sqrt(x * x + y * y) + 2;
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.Opaque, true);
            TabStop = false; Bounds = new Rectangle(Point.Empty, previous.Size); Anchor = AnchorStyles.Top | AnchorStyles.Bottom | AnchorStyles.Left | AnchorStyles.Right;
            timer.Tick += (s, e) => { if (elapsed.ElapsedMilliseconds >= 480) Finish(); else Invalidate(); };
        }
        internal void Start() { elapsed.Start(); timer.Start(); }
        protected override void OnPaint(PaintEventArgs e) {
            e.Graphics.DrawImageUnscaled(before, Point.Empty);
            double progress = Math.Min(1, elapsed.Elapsed.TotalMilliseconds / 480), eased = 1 - Math.Pow(1 - progress, 3);
            float current = (float)(radius * eased);
            if (current <= 0) return;
            var state = e.Graphics.Save();
            using (var circle = new GraphicsPath()) {
                circle.AddEllipse(origin.X - current, origin.Y - current, current * 2, current * 2);
                e.Graphics.SetClip(circle); e.Graphics.DrawImageUnscaled(after, Point.Empty);
            }
            e.Graphics.Restore(state);
        }
        protected override void OnSizeChanged(EventArgs e) { base.OnSizeChanged(e); if (elapsed.IsRunning) Finish(); }
        private void Finish() { if (finished) return; finished = true; timer.Stop(); if (Parent != null) Parent.Controls.Remove(this); Dispose(); completed(); }
        protected override void Dispose(bool disposing) { if (disposing) { timer.Dispose(); before.Dispose(); after.Dispose(); } base.Dispose(disposing); }
    }
}
