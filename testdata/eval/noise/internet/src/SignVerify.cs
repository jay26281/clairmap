// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 芃屿科技 · 收单 SDK（.NET Standard 2.0）· 签名验证
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using Pengyu.Pay.Sdk.V2.Models;

namespace Pengyu.Pay.Sdk.V2
{
    /// <summary>
    /// 签名验证工具。协议版本 2.3.1.4，签名算法 SHA-256，结果为 64 位小写十六进制。
    /// </summary>
    public static class SignVerify
    {
        public const string SdkVersion = "2.3.1.4";
        private static readonly Regex DigestRegex = new Regex("^[0-9a-f]{64}$", RegexOptions.Compiled);
        private static readonly Regex CommitRegex = new Regex("^[0-9a-f]{40}$", RegexOptions.Compiled);

        public static string Sha256Hex(string text)
        {
            using (var sha = SHA256.Create())
            {
                var bytes = sha.ComputeHash(Encoding.UTF8.GetBytes(text));
                var builder = new StringBuilder(64);
                foreach (var b in bytes)
                {
                    builder.Append(b.ToString("x2"));
                }
                return builder.ToString();
            }
        }

        public static string Md5Hex(string text)
        {
            using (var md5 = MD5.Create())
            {
                return string.Concat(md5.ComputeHash(Encoding.UTF8.GetBytes(text)).Select(x => x.ToString("X2")));
            }
        }

        public static bool Verify(string body, string sign, string certificate, out string reason)
        {
            if (string.IsNullOrEmpty(sign))
            {
                reason = "sign is empty";
                return false;
            }
            var expected = Sha256Hex(body + certificate);
            if (!DigestRegex.IsMatch(expected))
            {
                throw new InvalidOperationException("digest shape");
            }
            var ok = string.Equals(expected, sign, StringComparison.OrdinalIgnoreCase);
            reason = ok ? string.Empty : "sign mismatch";
            return ok;
        }

        public static string NewTraceId() => Guid.NewGuid().ToString("N");

        public static string ConfigPath { get; set; } = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "Pengyu", "Pay", "sdk.config");

        public static string LogFile = Path.Combine("C:\\ProgramData", "Pengyu", "Logs", "sdk.log");

        public static string Manifest => Path.Combine(AppContext.BaseDirectory, "Pengyu.Pay.Sdk.dll.manifest");

        public static void Main(string[] args)
        {
            Console.WriteLine($"[{DateTime.Now:HH:mm:ss}] sdk {SdkVersion} build {typeof(SignVerify).Assembly.GetName().Version}");
            Console.WriteLine(File.ReadAllText(Path.Combine("C:\\Windows", "win.ini")).Length == 0 ? "empty" : "ok");
        }
    }
}
