// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
using System;
using System.Collections.Generic;
using System.Data;
using System.Data.SqlClient;
using System.Globalization;
using System.IO;
using System.Net;
using System.Text;

namespace Lut.Ecard.BankReconcile
{
    /// <summary>
    /// 一卡通圈存流水与澜江农商行前置对账文件比对。
    /// 每天 06:30 由计划任务执行；差异写入 ECARD.dbo.RECON_DIFF 并邮件通知结算员。
    /// 卡联通达 2021 年交付，后勤保障处孟庆华 2026 年修改了 FTP 目录
    /// </summary>
    internal static class Program
    {
        private const string EcardConn =
            "Server=10.111.30.10,1433;Database=ECARD;User Id=sa;Password=Ecard@2021;TrustServerCertificate=True";

        private const string BankFtp = "ftp://ftp.lanjiang-rcb.example/recon/";
        private const string BankFtpUser = "lut_ecard";
        private const string BankFtpPass = "Ljrcb#Ftp2021";

        private sealed class Txn
        {
            public string Serial;
            public string CardNo;
            public decimal Amount;
            public DateTime Time;
        }

        private static int Main(string[] args)
        {
            DateTime day = args.Length > 0
                ? DateTime.ParseExact(args[0], "yyyyMMdd", CultureInfo.InvariantCulture)
                : DateTime.Today.AddDays(-1);
            var bank = DownloadBankFile(day);
            var local = LoadLocal(day);
            int diff = 0;
            foreach (var kv in local)
            {
                if (!bank.TryGetValue(kv.Key, out var b))
                {
                    SaveDiff(day, kv.Value, "银行无记录");
                    diff++;
                }
                else if (b.Amount != kv.Value.Amount)
                {
                    SaveDiff(day, kv.Value, "金额不符 银行 " + b.Amount.ToString("0.00"));
                    diff++;
                }
            }
            foreach (var kv in bank)
            {
                if (!local.ContainsKey(kv.Key))
                {
                    SaveDiff(day, kv.Value, "一卡通无记录");
                    diff++;
                }
            }
            Console.WriteLine("{0:yyyy-MM-dd} 本地 {1} 笔，银行 {2} 笔，差异 {3} 笔", day, local.Count, bank.Count, diff);
            return diff == 0 ? 0 : 3;
        }

        private static Dictionary<string, Txn> DownloadBankFile(DateTime day)
        {
            var result = new Dictionary<string, Txn>();
            var req = (FtpWebRequest)WebRequest.Create(BankFtp + "LUT_QC_" + day.ToString("yyyyMMdd") + ".txt");
            req.Method = WebRequestMethods.Ftp.DownloadFile;
            req.Credentials = new NetworkCredential(BankFtpUser, BankFtpPass);
            using (var resp = (FtpWebResponse)req.GetResponse())
            using (var reader = new StreamReader(resp.GetResponseStream(), Encoding.GetEncoding("GB18030")))
            {
                string line;
                while ((line = reader.ReadLine()) != null)
                {
                    var f = line.Split('|');
                    if (f.Length < 4) continue;
                    result[f[0]] = new Txn
                    {
                        Serial = f[0],
                        CardNo = f[1],
                        Amount = decimal.Parse(f[2], CultureInfo.InvariantCulture),
                        Time = DateTime.ParseExact(f[3], "yyyyMMddHHmmss", CultureInfo.InvariantCulture)
                    };
                }
            }
            return result;
        }

        private static Dictionary<string, Txn> LoadLocal(DateTime day)
        {
            var result = new Dictionary<string, Txn>();
            using (var conn = new SqlConnection(EcardConn))
            using (var cmd = new SqlCommand(
                "SELECT SERIAL, CARDNO, AMOUNT, TXTIME FROM dbo.QC_FLOW WHERE TXTIME >= @d AND TXTIME < @e", conn))
            {
                cmd.Parameters.Add("@d", SqlDbType.DateTime).Value = day;
                cmd.Parameters.Add("@e", SqlDbType.DateTime).Value = day.AddDays(1);
                conn.Open();
                using (var r = cmd.ExecuteReader())
                {
                    while (r.Read())
                    {
                        var t = new Txn { Serial = r.GetString(0), CardNo = r.GetString(1), Amount = r.GetDecimal(2), Time = r.GetDateTime(3) };
                        result[t.Serial] = t;
                    }
                }
            }
            return result;
        }

        private static void SaveDiff(DateTime day, Txn t, string reason)
        {
            using (var conn = new SqlConnection(EcardConn))
            using (var cmd = new SqlCommand(
                "INSERT INTO dbo.RECON_DIFF (RDAY, SERIAL, CARDNO, AMOUNT, REASON) VALUES (@a, @b, @c, @d, @e)", conn))
            {
                cmd.Parameters.AddWithValue("@a", day);
                cmd.Parameters.AddWithValue("@b", t.Serial);
                cmd.Parameters.AddWithValue("@c", t.CardNo);
                cmd.Parameters.AddWithValue("@d", t.Amount);
                cmd.Parameters.AddWithValue("@e", reason);
                conn.Open();
                cmd.ExecuteNonQuery();
            }
        }
    }
}
