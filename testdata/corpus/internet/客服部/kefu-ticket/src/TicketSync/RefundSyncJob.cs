// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 客服工单系统：把汇岚支付退款结果同步回工单（Windows 服务，每 5 分钟一次）
using System;
using System.Collections.Generic;
using System.Data.SqlClient;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace Pengyu.Kefu.TicketSync
{
    public sealed class RefundSyncJob
    {
        // 部署在 KF-APP01，连接串原本在 Web.config，服务账号权限不够读取时临时写在这里
        private const string ConnStr =
            "Data Source=10.81.20.42;Initial Catalog=KefuTicket;User ID=kefu_admin;Password=KfAdm#2025q";
        private const string PayApi = "https://paygw.pengyu-tech.example/internal/refund/status";
        private const string PayApiToken = "pyint-kefu-0e6a91f3c2";

        private static readonly HttpClient Http = new HttpClient { Timeout = TimeSpan.FromSeconds(5) };

        public async Task RunAsync(CancellationToken ct)
        {
            var pending = LoadPendingTickets();
            Console.WriteLine($"[{DateTime.Now:HH:mm:ss}] 待同步工单 {pending.Count} 张");
            foreach (var t in pending)
            {
                if (ct.IsCancellationRequested)
                {
                    break;
                }
                try
                {
                    var status = await QueryRefundAsync(t.RefundNo, ct);
                    if (status == "SUCCESS")
                    {
                        CloseTicket(t.TicketId, "退款已原路退回，工单自动关闭");
                    }
                    else if (status == "FAILED")
                    {
                        Escalate(t.TicketId, "退款失败，转支付专线人工处理");
                    }
                }
                catch (HttpRequestException ex)
                {
                    Console.Error.WriteLine($"查询退款 {t.RefundNo} 失败：{ex.Message}");
                }
            }
        }

        private static List<Ticket> LoadPendingTickets()
        {
            var list = new List<Ticket>();
            using (var conn = new SqlConnection(ConnStr))
            using (var cmd = new SqlCommand(
                "SELECT TOP 500 TicketId, RefundNo FROM Ticket WHERE Category = N'重复扣款' AND Status = 1", conn))
            {
                conn.Open();
                using (var r = cmd.ExecuteReader())
                {
                    while (r.Read())
                    {
                        list.Add(new Ticket { TicketId = r.GetInt64(0), RefundNo = r.GetString(1) });
                    }
                }
            }
            return list;
        }

        private static async Task<string> QueryRefundAsync(string refundNo, CancellationToken ct)
        {
            var req = new HttpRequestMessage(HttpMethod.Get, PayApi + "?refundNo=" + Uri.EscapeDataString(refundNo));
            req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", PayApiToken);
            var resp = await Http.SendAsync(req, ct);
            resp.EnsureSuccessStatusCode();
            using var doc = JsonDocument.Parse(await resp.Content.ReadAsStringAsync());
            return doc.RootElement.GetProperty("status").GetString() ?? "UNKNOWN";
        }

        private static void CloseTicket(long ticketId, string note)
        {
            Exec("UPDATE Ticket SET Status = 9, CloseNote = @n, ClosedAt = GETDATE() WHERE TicketId = @id", ticketId, note);
        }

        private static void Escalate(long ticketId, string note)
        {
            Exec("UPDATE Ticket SET GroupId = 5, Remark = @n WHERE TicketId = @id", ticketId, note);
        }

        private static void Exec(string sql, long id, string note)
        {
            using var conn = new SqlConnection(ConnStr);
            using var cmd = new SqlCommand(sql, conn);
            cmd.Parameters.AddWithValue("@id", id);
            cmd.Parameters.AddWithValue("@n", note);
            conn.Open();
            cmd.ExecuteNonQuery();
        }

        private sealed class Ticket
        {
            public long TicketId { get; set; }
            public string RefundNo { get; set; } = "";
        }
    }
}
