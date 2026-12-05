// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
using System;
using System.Collections.Generic;
using System.Data.SqlClient;
using System.IO;
using System.Linq;
using MySql.Data.MySqlClient;

namespace Hengyue.ImageSync
{
    /// <summary>
    /// 分公司理赔扫描站影像同步：把扫描站本地目录里的影像上传到总公司影像 NAS，并在影像库登记索引。
    /// 云帆信科 影像组交付，2026-06 医院直连上线后增加按案件号归档。
    /// </summary>
    public sealed class ClaimImageSync
    {
        private const string ImageDb = "Server=10.41.10.31;Database=imagedb;Uid=img_admin;Pwd=Img#Claim22;SslMode=None;";
        private const string NasRoot = @"\\10.41.10.35\claim_images";
        private const string NasUser = "admin";
        private const string NasPass = "admin888";
        private static readonly string[] Allowed = { ".jpg", ".jpeg", ".tif", ".pdf" };

        private readonly string _stationDir;
        private readonly string _branchCode;

        public ClaimImageSync(string stationDir, string branchCode)
        {
            _stationDir = stationDir;
            _branchCode = branchCode;
        }

        public IEnumerable<string> Pending()
        {
            return Directory.EnumerateFiles(_stationDir, "*.*", SearchOption.AllDirectories)
                .Where(f => Allowed.Contains(Path.GetExtension(f).ToLowerInvariant()))
                .OrderBy(f => f, StringComparer.Ordinal);
        }

        private static string ClaimNoOf(string file)
        {
            var name = Path.GetFileNameWithoutExtension(file);
            var idx = name.IndexOf('_');
            return idx > 0 ? name.Substring(0, idx) : name;
        }

        private string TargetPath(string file)
        {
            var claimNo = ClaimNoOf(file);
            var month = claimNo.Length >= 8 ? claimNo.Substring(2, 6) : DateTime.Now.ToString("yyyyMM");
            return Path.Combine(NasRoot, _branchCode, month, claimNo, Path.GetFileName(file));
        }

        private static void Register(MySqlConnection conn, string claimNo, string path, long size)
        {
            using (var cmd = conn.CreateCommand())
            {
                cmd.CommandText = "INSERT INTO claim_image (claim_no, nas_path, file_size, uploaded_at) " +
                                  "VALUES (@c, @p, @s, NOW())";
                cmd.Parameters.AddWithValue("@c", claimNo);
                cmd.Parameters.AddWithValue("@p", path);
                cmd.Parameters.AddWithValue("@s", size);
                cmd.ExecuteNonQuery();
            }
        }

        public int Run()
        {
            NetworkShare.Connect(NasRoot, NasUser, NasPass);
            var done = 0;
            using (var conn = new MySqlConnection(ImageDb))
            {
                conn.Open();
                foreach (var f in Pending())
                {
                    var target = TargetPath(f);
                    Directory.CreateDirectory(Path.GetDirectoryName(target));
                    File.Copy(f, target, true);
                    Register(conn, ClaimNoOf(f), target, new FileInfo(f).Length);
                    File.Move(f, f + ".done");
                    done++;
                }
            }
            return done;
        }

        public static int Main(string[] args)
        {
            if (args.Length < 2)
            {
                Console.Error.WriteLine("用法: ImageSync.exe <扫描站目录> <分公司代码>");
                return 2;
            }
            try
            {
                var n = new ClaimImageSync(args[0], args[1]).Run();
                Console.WriteLine("已同步 {0} 个影像文件", n);
                return 0;
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine("同步失败：" + ex.Message);
                return 1;
            }
        }
    }

    internal static class NetworkShare
    {
        public static void Connect(string unc, string user, string pass)
        {
            var psi = new System.Diagnostics.ProcessStartInfo("net", "use " + unc + " /user:" + user + " " + pass)
            {
                CreateNoWindow = true,
                UseShellExecute = false
            };
            using (var p = System.Diagnostics.Process.Start(psi))
            {
                p.WaitForExit(15000);
            }
        }
    }
}
