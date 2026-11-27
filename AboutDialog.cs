using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace ProxyDesk {
    public sealed partial class MainForm {
        private readonly AntdUI.Button aboutButton = new AntdUI.Button();
        private DialogOverlay aboutOverlay;
        private AntdUI.Button aboutClose, updateButton, repositoryButton;
        private AntdUI.Label updateStatus;
        private GitHubRelease availableRelease;
        private CancellationTokenSource updateCancellation;
        private bool updateWorking;

        private void CloseAbout() {
            if (updateWorking && updateCancellation != null) updateCancellation.Cancel();
            if (aboutOverlay == null) return;
            var overlay = aboutOverlay; aboutOverlay = null;
            foreach (var button in new[] { aboutClose, updateButton, repositoryButton }) if (button != null) iconTemplates.Remove(button);
            Controls.Remove(overlay); overlay.Dispose();
            aboutClose = updateButton = repositoryButton = null; updateStatus = null; availableRelease = null;
            aboutButton.Focus();
        }
        private void OpenAbout() {
            if (updateWorking) return;
            CloseResult(); CloseAbout();
            var backdrop = new Bitmap(ClientSize.Width, ClientSize.Height); DrawToBitmap(backdrop, ClientRectangle);
            aboutOverlay = new DialogOverlay(backdrop, CloseAbout, new Size(560, 356)) { Font = Font, Bounds = ClientRectangle };
            var content = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 7, Margin = Padding.Empty, Padding = Padding.Empty };
            content.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            foreach (int height in new[] { 36, 12, 52, 40, 52 }) content.RowStyles.Add(new RowStyle(SizeType.Absolute, height));
            content.RowStyles.Add(new RowStyle(SizeType.Percent, 100)); content.RowStyles.Add(new RowStyle(SizeType.Absolute, 40));
            var header = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 2, Margin = Padding.Empty };
            header.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100)); header.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 36));
            header.Controls.Add(new AntdUI.Label { Text = "关于代理", Dock = DockStyle.Fill, Margin = Padding.Empty, Font = new Font(Font.FontFamily, 13F, FontStyle.Bold), TextMultiLine = false }, 0, 0);
            aboutClose = new AntdUI.Button { Dock = DockStyle.Fill, Margin = Padding.Empty, AccessibleName = "关闭关于" };
            StyleButton(aboutClose, "", ButtonStyle.Text); aboutClose.IconSvg = Palette.CloseIcon; aboutClose.Click += (s, e) => CloseAbout();
            header.Controls.Add(aboutClose, 1, 0); content.Controls.Add(header, 0, 0);
            var product = new AntdUI.Label { Text = "代理", Dock = DockStyle.Fill, Margin = Padding.Empty, TextMultiLine = false, Font = new Font(Font.FontFamily, 23F, FontStyle.Bold) };
            content.Controls.Add(product, 0, 2);
            content.Controls.Add(new AntdUI.Label { Text = "版本 " + AppInfo.Version + "   ·   Windows x64", Dock = DockStyle.Fill, Margin = Padding.Empty, Tag = "muted", TextMultiLine = false }, 0, 3);
            content.Controls.Add(new AntdUI.Label { Text = "管理中转与模型，转发 OpenAI 兼容请求。\r\n支持流式输出、请求头替换及模型和推理强度覆盖。", Dock = DockStyle.Fill, Margin = Padding.Empty, Tag = "muted", TextMultiLine = true, Font = new Font(Font.FontFamily, 9F), TextAlign = ContentAlignment.TopLeft }, 0, 4);
            updateStatus = new AntdUI.Label { Text = "从 GitHub 获取正式版本，更新时保留当前已保存的配置。", Dock = DockStyle.Fill, Margin = new Padding(0, 4, 0, 8), Tag = "muted", TextMultiLine = true, Font = new Font(Font.FontFamily, 9F), TextAlign = ContentAlignment.MiddleLeft };
            content.Controls.Add(updateStatus, 0, 5);
            var actions = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 3, Margin = Padding.Empty };
            actions.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 144)); actions.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100)); actions.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 172));
            repositoryButton = new AntdUI.Button { Dock = DockStyle.Fill, Margin = Padding.Empty }; StyleButton(repositoryButton, "GitHub 源码");
            repositoryButton.Click += (s, e) => { try { Process.Start(new ProcessStartInfo(AppInfo.RepositoryUrl) { UseShellExecute = true }); } catch (Exception error) { SetUpdateStatus(error.Message, "error"); } };
            updateButton = new AntdUI.Button { Dock = DockStyle.Fill, Margin = Padding.Empty }; StyleButton(updateButton, "检查更新", ButtonStyle.Primary); updateButton.IconSvg = Palette.DownloadIcon;
            updateButton.Click += async (s, e) => await UpdateClickedAsync();
            actions.Controls.Add(repositoryButton, 0, 0); actions.Controls.Add(updateButton, 2, 0); content.Controls.Add(actions, 0, 6);
            aboutOverlay.Dialog.Controls.Add(content); ApplyThemeTree(aboutOverlay.Dialog, Palette.Surface); aboutOverlay.Dialog.BackColor = Color.Transparent;
            Controls.Add(aboutOverlay); aboutOverlay.BringToFront(); aboutClose.Focus();
        }
        private void SetUpdateStatus(string text, string role) {
            if (updateStatus == null || updateStatus.IsDisposed) return;
            updateStatus.Text = text; updateStatus.Tag = role; updateStatus.ForeColor = role == "error" ? Palette.Error : role == "success" ? Palette.Success : muted;
        }
        private async Task UpdateClickedAsync() {
            if (updateWorking || busy) return;
            updateWorking = true; updateCancellation = new CancellationTokenSource();
            var cancellation = updateCancellation; var button = updateButton; string staged = null;
            button.Loading = true; button.Enabled = false;
            try {
                if (availableRelease == null) {
                    SetUpdateStatus("正在连接 GitHub 检查更新…", "muted");
                    var release = await UpdateService.CheckAsync(cancellation.Token);
                    if (aboutOverlay == null) return;
                    if (UpdateService.ReleaseVersion(release) <= new Version(AppInfo.Version)) { SetUpdateStatus("当前已是最新版本 v" + AppInfo.Version + "。", "success"); return; }
                    UpdateService.Asset(release); availableRelease = release;
                    button.Text = "更新至 " + release.tag_name;
                    SetUpdateStatus("发现新版本 " + release.tag_name + "，点击更新后将下载并自动重启。", "success");
                } else {
                    busy = true; ControlsState();
                    SetUpdateStatus("正在下载更新包…", "muted");
                    var progress = new Progress<int>(value => SetUpdateStatus("正在下载更新包… " + value + "%", "muted"));
                    var release = availableRelease;
                    staged = await UpdateService.DownloadAsync(release, progress, cancellation.Token);
                    cancellation.Token.ThrowIfCancellationRequested();
                    SetUpdateStatus("校验通过，正在准备重启…", "muted");
                    await bridge.Send("stop-if-idle", null);
                    UpdateInstaller.Start(staged, release); staged = null;
                    ExitApp();
                }
            } catch (OperationCanceledException) { SetUpdateStatus(cancellation.IsCancellationRequested ? "已取消更新。" : "连接 GitHub 超时，请稍后重试。", "muted"); }
            catch (Exception error) { SetUpdateStatus(error.Message, "error"); AddLog("更新未完成：" + error.Message); }
            finally {
                if (staged != null) { try { File.Delete(staged); } catch (IOException) { } catch (UnauthorizedAccessException) { } }
                updateWorking = false; busy = false; updateCancellation = null; cancellation.Dispose();
                if (!IsDisposed && !quitting) { ControlsState(); if (!button.IsDisposed) { button.Loading = false; button.Enabled = true; } }
            }
        }
    }
}
