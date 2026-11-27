using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Reflection;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace ProxyDesk {
    internal static class AppInfo {
        internal const string Version = "2.1.1";
        internal const string Repository = "charliecola/proxy";
        internal const string AssetName = "Proxy.exe";
        internal static string RepositoryUrl { get { return "https://github.com/" + Repository; } }
        internal static string MutexName { get { return "Local\\XingchiProxyDesktop-" + WindowsIdentity.GetCurrent().User.Value; } }
    }
    internal sealed class GitHubRelease {
        public string tag_name { get; set; }
        public string html_url { get; set; }
        public bool draft { get; set; }
        public bool prerelease { get; set; }
        public List<GitHubAsset> assets { get; set; }
    }
    internal sealed class GitHubAsset {
        public string name { get; set; }
        public string browser_download_url { get; set; }
        public string digest { get; set; }
        public long size { get; set; }
    }
    internal static class UpdateService {
        private static HttpClient Client() {
            ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
            var client = new HttpClient { Timeout = Timeout.InfiniteTimeSpan };
            client.DefaultRequestHeaders.UserAgent.ParseAdd("ProxyDesktop/" + AppInfo.Version);
            client.DefaultRequestHeaders.Accept.ParseAdd("application/vnd.github+json");
            client.DefaultRequestHeaders.Add("X-GitHub-Api-Version", "2022-11-28");
            return client;
        }
        internal static Version ReleaseVersion(GitHubRelease release) {
            Version value;
            if (release == null || String.IsNullOrEmpty(release.tag_name) || !Version.TryParse(release.tag_name.TrimStart('v', 'V'), out value)) throw new InvalidDataException("GitHub 版本号无效。");
            return value;
        }
        internal static GitHubAsset Asset(GitHubRelease release) {
            var asset = release.assets == null ? null : release.assets.SingleOrDefault(item => item.name == AppInfo.AssetName);
            if (asset == null) throw new InvalidDataException("该版本还没有 Windows 更新包。");
            if (asset.size < 1024 || asset.size > 256L * 1024 * 1024) throw new InvalidDataException("更新包大小不符合预期。");
            if (String.IsNullOrEmpty(asset.digest) || !System.Text.RegularExpressions.Regex.IsMatch(asset.digest, "^sha256:[0-9a-fA-F]{64}$")) throw new InvalidDataException("更新包缺少 GitHub SHA-256 校验信息。");
            Uri address;
            if (!Uri.TryCreate(asset.browser_download_url, UriKind.Absolute, out address) || address.Scheme != "https" || address.Host != "github.com" || !address.AbsolutePath.StartsWith("/" + AppInfo.Repository + "/releases/download/", StringComparison.Ordinal)) throw new InvalidDataException("更新地址不属于当前 GitHub 仓库。");
            return asset;
        }
        internal static async Task<GitHubRelease> CheckAsync(CancellationToken cancellation) {
            using (var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation))
            using (var client = Client()) {
                timeout.CancelAfter(TimeSpan.FromSeconds(30));
                using (var response = await client.GetAsync("https://api.github.com/repos/" + AppInfo.Repository + "/releases/latest", timeout.Token)) {
                    if (response.StatusCode == HttpStatusCode.NotFound) throw new InvalidOperationException("GitHub 尚未发布正式版本，或仓库暂时不可访问。");
                    if (response.StatusCode == HttpStatusCode.Forbidden) throw new InvalidOperationException("GitHub 暂时拒绝检查更新，请稍后重试。");
                    if (!response.IsSuccessStatusCode) throw new IOException("检查更新失败，GitHub HTTP " + (int)response.StatusCode + "。");
                    var json = await response.Content.ReadAsStringAsync();
                    if (json.Length > 1024 * 1024) throw new InvalidDataException("GitHub 版本信息过大。");
                    var release = Store.Json().Deserialize<GitHubRelease>(json);
                    if (release == null || release.draft || release.prerelease) throw new InvalidDataException("没有可用的正式版本。");
                    ReleaseVersion(release);
                    return release;
                }
            }
        }
        internal static async Task<string> DownloadAsync(GitHubRelease release, IProgress<int> progress, CancellationToken cancellation) {
            var asset = Asset(release);
            string file = Path.Combine(Path.GetDirectoryName(PortableFile.SourcePath), ".proxy-update-" + Guid.NewGuid().ToString("N") + ".exe");
            try {
                using (var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation))
                using (var client = Client()) {
                    timeout.CancelAfter(TimeSpan.FromMinutes(5));
                    using (var response = await client.GetAsync(asset.browser_download_url, HttpCompletionOption.ResponseHeadersRead, timeout.Token)) {
                        response.EnsureSuccessStatusCode();
                        Uri final = response.RequestMessage.RequestUri;
                        if (final.Scheme != "https" || (final.Host != "github.com" && !final.Host.EndsWith(".githubusercontent.com", StringComparison.OrdinalIgnoreCase))) throw new InvalidDataException("更新包跳转到了非 GitHub 下载地址。");
                        long received = 0; int last = -1;
                        using (var input = await response.Content.ReadAsStreamAsync())
                        using (var output = new FileStream(file, FileMode.CreateNew, FileAccess.Write, FileShare.None, 81920, true)) {
                            var buffer = new byte[81920]; int count;
                            while ((count = await input.ReadAsync(buffer, 0, buffer.Length, timeout.Token)) != 0) {
                                received += count;
                                if (received > asset.size) throw new InvalidDataException("更新包超过 GitHub 声明的大小。");
                                await output.WriteAsync(buffer, 0, count, timeout.Token);
                                int percent = (int)(received * 100 / asset.size);
                                if (progress != null && percent != last) { last = percent; progress.Report(percent); }
                            }
                            await output.FlushAsync(timeout.Token);
                        }
                    }
                }
                await Task.Run(() => VerifyPackage(file, release.tag_name, asset.digest, asset.size), cancellation);
                return file;
            } catch { if (File.Exists(file)) File.Delete(file); throw; }
        }
        internal static void VerifyPackage(string file, string version, string digest, long size) {
            if (new FileInfo(file).Length != size) throw new InvalidDataException("更新包下载不完整。");
            string actual;
            using (var input = File.OpenRead(file)) using (var hash = SHA256.Create()) actual = "sha256:" + BitConverter.ToString(hash.ComputeHash(input)).Replace("-", "").ToLowerInvariant();
            if (!String.Equals(actual, digest, StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException("更新包 SHA-256 校验失败，未执行更新。");
            long payload;
            if (PortableFile.Read(file, out payload) != null) throw new InvalidDataException("公开更新包不应携带个人配置。");
            Version expected, actualVersion;
            if (!Version.TryParse(version.TrimStart('v', 'V'), out expected) || !Version.TryParse(FileVersionInfo.GetVersionInfo(file).FileVersion, out actualVersion) || expected.Major != actualVersion.Major || expected.Minor != actualVersion.Minor || expected.Build != actualVersion.Build) throw new InvalidDataException("更新包内部版本号与 GitHub 版本不一致。");
            AssemblyName.GetAssemblyName(file);
        }
    }
    internal sealed class UpdatePlan {
        public string target { get; set; }
        public string staged { get; set; }
        public string version { get; set; }
        public string digest { get; set; }
        public long size { get; set; }
        public int parent { get; set; }
        public long parentStartedUtc { get; set; }
    }
    internal static class UpdateInstaller {
        internal static void RecordFailure(Exception error) {
            try {
                string directory = Path.Combine(Store.Root, "updates"); Directory.CreateDirectory(directory);
                File.WriteAllText(Path.Combine(directory, "last-error.log"), DateTime.Now.ToString("s") + "\r\n" + error.ToString(), new UTF8Encoding(false));
            } catch (IOException) { } catch (UnauthorizedAccessException) { }
        }
        internal static void Start(string staged, GitHubRelease release) {
            var asset = UpdateService.Asset(release);
            var process = Process.GetCurrentProcess();
            var plan = new UpdatePlan { target = PortableFile.SourcePath, staged = staged, version = release.tag_name, digest = asset.digest, size = asset.size, parent = process.Id, parentStartedUtc = process.StartTime.ToUniversalTime().Ticks };
            string directory = Path.Combine(Store.Root, "updates"); Directory.CreateDirectory(directory);
            string manifest = Path.Combine(directory, Guid.NewGuid().ToString("N") + ".json");
            File.WriteAllText(manifest, Store.Json().Serialize(plan), new UTF8Encoding(false));
            try {
                Process.Start(new ProcessStartInfo(Assembly.GetExecutingAssembly().Location, "--install-update \"" + manifest + "\"") { UseShellExecute = false, CreateNoWindow = true });
            } catch { File.Delete(manifest); throw; }
        }
        internal static void SignalReady(string name) {
            if (String.IsNullOrEmpty(name) || !name.StartsWith("Local\\ProxyUpdateReady-", StringComparison.Ordinal)) return;
            try { using (var signal = EventWaitHandle.OpenExisting(name)) signal.Set(); } catch (WaitHandleCannotBeOpenedException) { }
        }
        internal static void Run(string manifest) {
            UpdatePlan plan = null; string backup = null, newHost = null; bool replaced = false, complete = false;
            Process launcher = null;
            try {
                plan = Store.Json().Deserialize<UpdatePlan>(File.ReadAllText(manifest, Encoding.UTF8));
                if (plan == null || Path.GetFullPath(plan.target) == Path.GetFullPath(plan.staged) || Path.GetDirectoryName(Path.GetFullPath(plan.target)) != Path.GetDirectoryName(Path.GetFullPath(plan.staged)) || !Path.GetFileName(plan.staged).StartsWith(".proxy-update-", StringComparison.Ordinal)) throw new InvalidDataException("更新任务路径无效。");
                try {
                    using (var parent = Process.GetProcessById(plan.parent)) if (parent.StartTime.ToUniversalTime().Ticks == plan.parentStartedUtc && !parent.WaitForExit(20000)) throw new IOException("原程序仍在退出，尚未替换文件。");
                } catch (ArgumentException) { }
                UpdateService.VerifyPackage(plan.staged, plan.version, plan.digest, plan.size);
                string signalName = "Local\\ProxyUpdateReady-" + Guid.NewGuid().ToString("N");
                newHost = Path.Combine(Store.Root, "desktop-shell", plan.digest.Substring(7, 20).ToLowerInvariant(), "代理-host.exe");
                using (var signal = new EventWaitHandle(false, EventResetMode.ManualReset, signalName)) {
                    bool locked = false;
                    using (var mutex = new Mutex(false, AppInfo.MutexName)) {
                        try {
                            try { locked = mutex.WaitOne(5000); } catch (AbandonedMutexException) { locked = true; }
                            if (!locked) throw new IOException("另一个代理窗口仍在运行，未替换文件。");
                            long payload; string config = PortableFile.Read(plan.target, out payload);
                            if (config == null) throw new InvalidDataException("找不到本机已保存的配置，未替换文件。");
                            var settings = Store.Json().Deserialize<Settings>(config);
                            if (settings == null || settings.Profiles == null || settings.Profiles.Count == 0) throw new InvalidDataException("本机配置不完整，未替换文件。");
                            PortableFile.SaveTo(plan.staged, config);
                            backup = plan.target + ".previous-" + Guid.NewGuid().ToString("N");
                            File.Replace(plan.staged, plan.target, backup); replaced = true;
                        } finally { if (locked) mutex.ReleaseMutex(); }
                    }
                    launcher = Process.Start(new ProcessStartInfo(plan.target, "--updated \"" + signalName + "\"") { UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = Path.GetDirectoryName(plan.target) });
                    if (!signal.WaitOne(45000)) throw new IOException("新版未能完成启动。");
                    complete = true;
                }
            } catch (Exception error) {
                RecordFailure(error);
                string message = error.Message;
                if (replaced && !complete) {
                    try {
                        if (launcher != null && !launcher.HasExited) { launcher.Kill(); launcher.WaitForExit(5000); }
                        foreach (var candidate in Process.GetProcessesByName("代理-host")) {
                            using (candidate) {
                                try { if (String.Equals(candidate.MainModule.FileName, newHost, StringComparison.OrdinalIgnoreCase)) { candidate.Kill(); candidate.WaitForExit(5000); } } catch (InvalidOperationException) { }
                            }
                        }
                        Thread.Sleep(500); File.Replace(backup, plan.target, null);
                        Process.Start(new ProcessStartInfo(plan.target) { UseShellExecute = false, CreateNoWindow = true });
                        message += "\r\n已恢复原版本和原配置。";
                    } catch (Exception restoreError) { message += "\r\n恢复未完成：" + restoreError.Message + "\r\n原文件备份：" + backup; }
                } else if (plan != null) {
                    try { Process.Start(new ProcessStartInfo(plan.target) { UseShellExecute = false, CreateNoWindow = true }); } catch { }
                }
                MessageBox.Show(message, "更新未完成", MessageBoxButtons.OK, MessageBoxIcon.Error);
            } finally {
                if (launcher != null) launcher.Dispose();
                if (complete && backup != null) TryDelete(backup);
                if (plan != null && plan.staged != null) TryDelete(plan.staged);
                TryDelete(manifest);
            }
        }
        private static void TryDelete(string file) { try { if (File.Exists(file)) File.Delete(file); } catch (IOException) { } catch (UnauthorizedAccessException) { } }
    }
}
