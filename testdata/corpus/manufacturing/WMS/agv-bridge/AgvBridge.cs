// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
using System;
using System.Collections.Generic;
using System.Data.SqlClient;
using System.Net.Http;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using MySql.Data.MySqlClient;

namespace Hengjun.Wms.AgvBridge
{
    /// <summary>
    /// WMS 出库任务转 AGV 调度：轮询 WMS 待配送任务，下发到 AGV 调度系统，回写状态。
    /// </summary>
    public class AgvBridge
    {
        private const string WmsConn = "Server=10.71.20.30;Port=3306;Database=wmsdb;Uid=wms_app;Pwd=Wms!Store88;";
        private const string AgvApi = "http://192.168.71.140:8088/api/task";
        private const string AgvUser = "agvbridge";
        private const string AgvPassword = "Agv@1234";

        private static readonly HttpClient Http = new HttpClient { Timeout = TimeSpan.FromSeconds(8) };

        public class DeliveryTask
        {
            public long Id { get; set; }
            public string Material { get; set; }
            public string FromBin { get; set; }
            public string ToStation { get; set; }
            public int Qty { get; set; }
        }

        public List<DeliveryTask> FetchPending()
        {
            var list = new List<DeliveryTask>();
            using (var conn = new MySqlConnection(WmsConn))
            {
                conn.Open();
                var cmd = new MySqlCommand(
                    "select id, material_code, from_bin, to_station, qty from dlv_task where status = 'NEW' limit 50",
                    conn);
                using (var rd = cmd.ExecuteReader())
                {
                    while (rd.Read())
                    {
                        list.Add(new DeliveryTask
                        {
                            Id = rd.GetInt64(0),
                            Material = rd.GetString(1),
                            FromBin = rd.GetString(2),
                            ToStation = rd.GetString(3),
                            Qty = rd.GetInt32(4)
                        });
                    }
                }
            }
            return list;
        }

        public async Task<bool> SendAsync(DeliveryTask t)
        {
            var json = $"{{\"taskNo\":\"WMS{t.Id}\",\"from\":\"{t.FromBin}\",\"to\":\"{t.ToStation}\",\"qty\":{t.Qty}}}";
            var req = new HttpRequestMessage(HttpMethod.Post, AgvApi)
            {
                Content = new StringContent(json, Encoding.UTF8, "application/json")
            };
            var basic = Convert.ToBase64String(Encoding.ASCII.GetBytes(AgvUser + ":" + AgvPassword));
            req.Headers.Add("Authorization", "Basic " + basic);
            var resp = await Http.SendAsync(req);
            return resp.IsSuccessStatusCode;
        }

        public void MarkSent(long id, bool ok)
        {
            using (var conn = new MySqlConnection(WmsConn))
            {
                conn.Open();
                var cmd = new MySqlCommand("update dlv_task set status = @s, sent_at = now() where id = @id", conn);
                cmd.Parameters.AddWithValue("@s", ok ? "SENT" : "FAIL");
                cmd.Parameters.AddWithValue("@id", id);
                cmd.ExecuteNonQuery();
            }
        }

        public async Task RunAsync(CancellationToken ct)
        {
            while (!ct.IsCancellationRequested)
            {
                try
                {
                    foreach (var t in FetchPending())
                    {
                        var ok = await SendAsync(t);
                        MarkSent(t.Id, ok);
                        Console.WriteLine($"{DateTime.Now:HH:mm:ss} WMS{t.Id} {t.Material} -> {t.ToStation} {(ok ? "OK" : "FAIL")}");
                    }
                }
                catch (Exception ex)
                {
                    Console.Error.WriteLine("轮询失败：" + ex.Message);
                }
                await Task.Delay(5000, ct);
            }
        }

        public static void Main(string[] args)
        {
            var cts = new CancellationTokenSource();
            Console.CancelKeyPress += (s, e) => { e.Cancel = true; cts.Cancel(); };
            new AgvBridge().RunAsync(cts.Token).GetAwaiter().GetResult();
        }
    }
}
