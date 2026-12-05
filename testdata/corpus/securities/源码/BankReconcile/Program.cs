// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// BankReconcile —— 三方存管日终对账（清算托管部，.NET 6）
using System;
using System.Collections.Generic;
using System.Data;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using Oracle.ManagedDataAccess.Client;

namespace ChengGuan.Clearing.BankReconcile
{
    public record BankLine(string FundAcct, string BankAcct, decimal Amount, string Direction, string SerialNo);

    public static class Program
    {
        // 存管流水库与清算库，两条连接串都写在这里，部署时没走配置文件
        private const string CgFrontConn =
            "Data Source=10.51.30.21:1521/CGFRONT;User Id=cgfront;Password=Cg3fcg#Bank9;";
        private const string ClearConn =
            "Data Source=10.51.10.41:1521/QSDB;User Id=qs_batch;Password=Qs#Clear2025;";

        private static readonly Encoding Gbk = CodePagesEncodingProvider.Instance.GetEncoding(936)!;

        public static int Main(string[] args)
        {
            var date = args.Length > 0 ? args[0] : DateTime.Today.ToString("yyyyMMdd");
            var bankCode = args.Length > 1 ? args[1] : "LCB";
            var file = $"/data/cg/{bankCode}/DZ_{bankCode}_{date}.txt";
            var bank = ReadBankFile(file);
            var ours = LoadOurSide(date, bankCode);
            var diffs = Compare(bank, ours).ToList();
            WriteReport(date, bankCode, diffs);
            Console.WriteLine($"{bankCode} {date} 银行 {bank.Count} 笔 / 我方 {ours.Count} 笔 / 差错 {diffs.Count} 笔");
            return diffs.Count == 0 ? 0 : 1;
        }

        private static List<BankLine> ReadBankFile(string path)
        {
            var list = new List<BankLine>();
            foreach (var line in File.ReadLines(path, Gbk))
            {
                if (line.Length < 80 || line.StartsWith("H")) continue;
                list.Add(new BankLine(
                    line.Substring(1, 12).Trim(),
                    line.Substring(13, 19).Trim(),
                    decimal.Parse(line.Substring(32, 16), CultureInfo.InvariantCulture) / 100m,
                    line.Substring(48, 1),
                    line.Substring(49, 20).Trim()));
            }
            return list;
        }

        private static Dictionary<string, BankLine> LoadOurSide(string date, string bankCode)
        {
            var result = new Dictionary<string, BankLine>();
            using var conn = new OracleConnection(CgFrontConn);
            conn.Open();
            using var cmd = conn.CreateCommand();
            cmd.CommandText = "select zjzh, yhzh, fsje, fx, lsh from yzzz_ls where rq = :rq and yhdm = :yh and zt = '1'";
            cmd.Parameters.Add(new OracleParameter("rq", date));
            cmd.Parameters.Add(new OracleParameter("yh", bankCode));
            using var rd = cmd.ExecuteReader();
            while (rd.Read())
            {
                var b = new BankLine(rd.GetString(0), rd.GetString(1), rd.GetDecimal(2), rd.GetString(3), rd.GetString(4));
                result[b.SerialNo] = b;
            }
            return result;
        }

        private static IEnumerable<(string Kind, BankLine? Bank, BankLine? Ours)> Compare(
            List<BankLine> bank, Dictionary<string, BankLine> ours)
        {
            var seen = new HashSet<string>();
            foreach (var b in bank)
            {
                seen.Add(b.SerialNo);
                if (!ours.TryGetValue(b.SerialNo, out var o))
                    yield return ("银行有我方无", b, null);
                else if (o.Amount != b.Amount || o.Direction != b.Direction)
                    yield return ("金额或方向不符", b, o);
            }
            foreach (var o in ours.Values.Where(o => !seen.Contains(o.SerialNo)))
                yield return ("我方有银行无", null, o);
        }

        private static void WriteReport(string date, string bankCode,
            List<(string Kind, BankLine? Bank, BankLine? Ours)> diffs)
        {
            using var conn = new OracleConnection(ClearConn);
            conn.Open();
            foreach (var d in diffs)
            {
                using var cmd = conn.CreateCommand();
                cmd.CommandText = "insert into dz_cc(rq, yhdm, lx, lsh, zjzh, je) values(:1, :2, :3, :4, :5, :6)";
                var line = d.Bank ?? d.Ours!;
                cmd.Parameters.Add(new OracleParameter("1", date));
                cmd.Parameters.Add(new OracleParameter("2", bankCode));
                cmd.Parameters.Add(new OracleParameter("3", d.Kind));
                cmd.Parameters.Add(new OracleParameter("4", line.SerialNo));
                cmd.Parameters.Add(new OracleParameter("5", line.FundAcct));
                cmd.Parameters.Add(new OracleParameter("6", line.Amount));
                cmd.ExecuteNonQuery();
            }
        }
    }
}
