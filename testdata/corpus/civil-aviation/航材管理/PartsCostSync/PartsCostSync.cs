// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
using System;
using System.Collections.Generic;
using System.Data;
using System.Data.SqlClient;
using Oracle.ManagedDataAccess.Client;

namespace Qiongyi.Parts.CostSync
{
    /// <summary>
    /// 把航材管理系统当月领料出库按机号、工卡号汇总，写入财务成本中间库，月底由财务部冷佳核对。
    /// </summary>
    public static class PartsCostSync
    {
        private const string PartsDb =
            "Data Source=10.101.40.20:1521/PARTSDB;User Id=parts_admin;Password=Parts#Qy2024;";
        private const string FinanceDb =
            "Server=10.101.10.60;Database=CostStage;User Id=fin_sync;Password=Fin#Sync2025;";

        private sealed class IssueLine
        {
            public string Tail;
            public string WorkCard;
            public string PartNo;
            public int Qty;
            public decimal UnitCost;
            public decimal Amount => Qty * UnitCost;
        }

        private static List<IssueLine> LoadIssues(DateTime month)
        {
            var list = new List<IssueLine>();
            using (var conn = new OracleConnection(PartsDb))
            {
                conn.Open();
                var cmd = conn.CreateCommand();
                cmd.CommandText =
                    "SELECT tail_no, workcard_no, part_no, qty, unit_cost FROM parts_issue " +
                    "WHERE issue_date >= :d1 AND issue_date < :d2 AND status = 'POSTED'";
                cmd.Parameters.Add(new OracleParameter("d1", month));
                cmd.Parameters.Add(new OracleParameter("d2", month.AddMonths(1)));
                using (var r = cmd.ExecuteReader())
                {
                    while (r.Read())
                    {
                        list.Add(new IssueLine
                        {
                            Tail = r.GetString(0),
                            WorkCard = r.IsDBNull(1) ? "" : r.GetString(1),
                            PartNo = r.GetString(2),
                            Qty = r.GetInt32(3),
                            UnitCost = r.GetDecimal(4)
                        });
                    }
                }
            }
            return list;
        }

        private static Dictionary<string, decimal> ByTail(IEnumerable<IssueLine> lines)
        {
            var sum = new Dictionary<string, decimal>(StringComparer.Ordinal);
            foreach (var l in lines)
            {
                sum.TryGetValue(l.Tail, out var v);
                sum[l.Tail] = v + l.Amount;
            }
            return sum;
        }

        private static void WriteStage(DateTime month, IEnumerable<IssueLine> lines)
        {
            using (var conn = new SqlConnection(FinanceDb))
            {
                conn.Open();
                using (var tx = conn.BeginTransaction())
                {
                    var del = new SqlCommand("DELETE FROM parts_cost WHERE period = @p", conn, tx);
                    del.Parameters.AddWithValue("@p", month.ToString("yyyyMM"));
                    del.ExecuteNonQuery();
                    foreach (var l in lines)
                    {
                        var ins = new SqlCommand(
                            "INSERT INTO parts_cost(period, tail_no, workcard_no, part_no, qty, amount) " +
                            "VALUES (@p, @t, @w, @n, @q, @a)", conn, tx);
                        ins.Parameters.AddWithValue("@p", month.ToString("yyyyMM"));
                        ins.Parameters.AddWithValue("@t", l.Tail);
                        ins.Parameters.AddWithValue("@w", l.WorkCard);
                        ins.Parameters.AddWithValue("@n", l.PartNo);
                        ins.Parameters.AddWithValue("@q", l.Qty);
                        ins.Parameters.AddWithValue("@a", l.Amount);
                        ins.ExecuteNonQuery();
                    }
                    tx.Commit();
                }
            }
        }

        public static int Main(string[] args)
        {
            var month = args.Length > 0
                ? DateTime.ParseExact(args[0], "yyyyMM", null)
                : new DateTime(DateTime.Today.Year, DateTime.Today.Month, 1).AddMonths(-1);
            var lines = LoadIssues(month);
            WriteStage(month, lines);
            foreach (var kv in ByTail(lines))
            {
                Console.WriteLine("{0}\t{1:N2}", kv.Key, kv.Value);
            }
            Console.WriteLine("{0:yyyy-MM} 共同步领料 {1} 行", month, lines.Count);
            return 0;
        }
    }
}
