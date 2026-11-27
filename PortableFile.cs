using System;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;

namespace ProxyDesk {
    public static class PortableFile {
        private static readonly byte[] Marker = Encoding.ASCII.GetBytes("PROXY-CONFIG-V1!");
        private static string source;
        public static string SourcePath { get { return source ?? Assembly.GetExecutingAssembly().Location; } }
        public static void UseSource(string path) { source = Path.GetFullPath(path); }

        public static string Read(string path, out long payloadLength) {
            using (var input = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) {
                payloadLength = input.Length;
                int footer = Marker.Length + sizeof(long);
                if (input.Length < footer) return null;
                input.Position = input.Length - Marker.Length;
                byte[] marker = new byte[Marker.Length]; ReadExactly(input, marker);
                for (int i = 0; i < marker.Length; i++) if (marker[i] != Marker[i]) return null;
                input.Position = input.Length - footer;
                byte[] size = new byte[sizeof(long)]; ReadExactly(input, size);
                long length = BitConverter.ToInt64(size, 0);
                if (length < 2 || length > 4 * 1024 * 1024 || length > input.Length - footer) throw new InvalidDataException("EXE 中的配置数据不完整。");
                payloadLength = input.Length - footer - length;
                input.Position = payloadLength;
                byte[] json = new byte[(int)length]; ReadExactly(input, json);
                return Encoding.UTF8.GetString(json);
            }
        }
        private static void ReadExactly(Stream input, byte[] bytes) {
            int offset = 0;
            while (offset < bytes.Length) {
                int count = input.Read(bytes, offset, bytes.Length - offset);
                if (count == 0) throw new EndOfStreamException("EXE 数据未完整读取。");
                offset += count;
            }
        }
        private static void CopyPayload(Stream input, Stream output, long length) {
            byte[] buffer = new byte[81920];
            while (length > 0) {
                int count = input.Read(buffer, 0, (int)Math.Min(length, buffer.Length));
                if (count == 0) throw new EndOfStreamException("EXE 数据未完整读取。");
                output.Write(buffer, 0, count); length -= count;
            }
        }
        public static void Save(string json) {
            SaveTo(SourcePath, json);
        }
        internal static void SaveTo(string target, string json) {
            long length; Read(target, out length);
            string temp = target + "." + Guid.NewGuid().ToString("N") + ".tmp";
            byte[] bytes = Encoding.UTF8.GetBytes(json);
            try {
                using (var input = new FileStream(target, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete))
                using (var output = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None)) {
                    CopyPayload(input, output, length);
                    output.Write(bytes, 0, bytes.Length);
                    byte[] size = BitConverter.GetBytes((long)bytes.Length); output.Write(size, 0, size.Length);
                    output.Write(Marker, 0, Marker.Length); output.Flush(true);
                }
                System.IO.File.Replace(temp, target, null);
            } finally { if (System.IO.File.Exists(temp)) System.IO.File.Delete(temp); }
        }
        public static void LaunchHost(bool testStream = false, string updateReadyEvent = null) {
            string original = Assembly.GetExecutingAssembly().Location; long length; Read(original, out length);
            string version;
            using (var hash = SHA256.Create())
            using (var input = new FileStream(original, FileMode.Open, FileAccess.Read, FileShare.Read)) {
                byte[] buffer = new byte[81920]; long remaining = length;
                while (remaining > 0) {
                    int count = input.Read(buffer, 0, (int)Math.Min(remaining, buffer.Length));
                    if (count == 0) throw new EndOfStreamException();
                    hash.TransformBlock(buffer, 0, count, null, 0); remaining -= count;
                }
                hash.TransformFinalBlock(new byte[0], 0, 0);
                version = BitConverter.ToString(hash.Hash).Replace("-", "").Substring(0, 20).ToLowerInvariant();
            }
            string directory = Path.Combine(Store.Root, "desktop-shell", version); Directory.CreateDirectory(directory);
            string host = Path.Combine(directory, "代理-host.exe");
            if (!System.IO.File.Exists(host)) {
                string temp = host + "." + Guid.NewGuid().ToString("N") + ".tmp";
                try {
                    using (var input = new FileStream(original, FileMode.Open, FileAccess.Read, FileShare.Read))
                    using (var output = System.IO.File.Create(temp)) CopyPayload(input, output, length);
                    try { System.IO.File.Move(temp, host); } catch (IOException) { if (!System.IO.File.Exists(host)) throw; }
                } finally { if (System.IO.File.Exists(temp)) System.IO.File.Delete(temp); }
            }
            Process.Start(new ProcessStartInfo(host, "--portable-host \"" + original + "\"" + (testStream ? " --test-stream" : "") + (String.IsNullOrEmpty(updateReadyEvent) ? "" : " --update-ready \"" + updateReadyEvent + "\"")) { UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = Path.GetDirectoryName(original) });
        }
    }
}
