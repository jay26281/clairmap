// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
using System;
using System.Collections.Generic;
using System.Data;
using System.Data.Common;
using System.Globalization;

namespace Kunyu.FuelBridge
{
    /// <summary>
    /// 燃料验收数据同步到 ERP 应付：每晚 23:30 由计划任务调用。
    /// 澜拓电力 2025-11 交付，2026-03 付秀霞提需求增加热值调价。
    /// </summary>
    public sealed class FuelSync
    {
        private const string FuelDb = "Server=10.31.20.32;Port=3306;Database=fueldb;Uid=fuel_admin;Pwd=Fuel#Ky2024;";
        private const string ErpDb = "Data Source=10.31.20.10:1521/ERPPRD;User Id=erp_sys;Password=Erp!Kunyu2022;";
        private const decimal BasePrice = 812m;
        private const decimal PerHundredKcal = 16m;

        private readonly DbProviderFactory _mysql;
        private readonly DbProviderFactory _oracle;

        public FuelSync(DbProviderFactory mysql, DbProviderFactory oracle)
        {
            _mysql = mysql;
            _oracle = oracle;
        }

        public sealed class Receipt
        {
            public string BatchNo { get; set; }
            public string Supplier { get; set; }
            public decimal Tons { get; set; }
            public int Kcal { get; set; }
            public DateTime Date { get; set; }
        }

        public static decimal UnitPrice(int kcal)
        {
            decimal delta = (kcal - 4800) / 100m;
            return Math.Round(BasePrice + Math.Floor(delta) * PerHundredKcal, 2);
        }

        public IList<Receipt> LoadReceipts(DateTime day)
        {
            var list = new List<Receipt>();
            using (DbConnection conn = _mysql.CreateConnection())
            {
                conn.ConnectionString = FuelDb;
                conn.Open();
                using (DbCommand cmd = conn.CreateCommand())
                {
                    cmd.CommandText = "select batch_no, supplier, tons, kcal, recv_date from receipt where recv_date = @d";
                    DbParameter p = cmd.CreateParameter();
                    p.ParameterName = "@d";
                    p.Value = day.Date;
                    cmd.Parameters.Add(p);
                    using (DbDataReader r = cmd.ExecuteReader())
                    {
                        while (r.Read())
                        {
                            list.Add(new Receipt
                            {
                                BatchNo = r.GetString(0),
                                Supplier = r.GetString(1),
                                Tons = r.GetDecimal(2),
                                Kcal = r.GetInt32(3),
                                Date = r.GetDateTime(4),
                            });
                        }
                    }
                }
            }
            return list;
        }

        public int PushToErp(IList<Receipt> receipts)
        {
            int n = 0;
            using (DbConnection conn = _oracle.CreateConnection())
            {
                conn.ConnectionString = ErpDb;
                conn.Open();
                foreach (Receipt rc in receipts)
                {
                    using (DbCommand cmd = conn.CreateCommand())
                    {
                        decimal amount = Math.Round(rc.Tons * UnitPrice(rc.Kcal), 2);
                        cmd.CommandText = string.Format(CultureInfo.InvariantCulture,
                            "insert into ap_fuel_invoice(batch_no, supplier, amount, inv_date) values('{0}','{1}',{2},sysdate)",
                            rc.BatchNo, rc.Supplier.Replace("'", "''"), amount);
                        n += cmd.ExecuteNonQuery();
                    }
                }
            }
            return n;
        }
    }
}
