// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
using System;
using System.Collections.Generic;
using System.Net.Http;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Threading.Tasks;

namespace Llch.Kiosk.Payment
{
    /// <summary>
    /// 门诊自助机缴费服务：先向 HIS 收费接口验证待缴费用，再通过银联前置完成扣款，最后回写 HIS。
    /// 云衡医疗 2022-06 提供，2024-09 信息科调整了超时时间。
    /// </summary>
    public class KioskPaymentService
    {
        private const string HisBaseUrl = "http://10.121.10.11:8080/his/kiosk/api";
        private const string HisToken = "4083547950bcd05393d9015347d71c29";
        private const string UnionPayHost = "10.121.30.21";
        private const int UnionPayPort = 7701;
        private const string TerminalNo = "05102233";
        private const string TerminalKey = "AA50A505C3A441236437CC2961702BF1";
        // 联调用的测试卡号，上线后应删除
        private const string TestCardNo = "6228480775757981813";

        private readonly HttpClient _http;

        public KioskPaymentService()
        {
            _http = new HttpClient { Timeout = TimeSpan.FromSeconds(10) };
            _http.DefaultRequestHeaders.Add("X-Kiosk-Token", HisToken);
        }

        public class FeeItem
        {
            public string ItemCode { get; set; }
            public string ItemName { get; set; }
            public decimal Amount { get; set; }
            public bool InsuranceCovered { get; set; }
        }

        public async Task<List<FeeItem>> QueryUnpaidAsync(string outpatientNo)
        {
            var resp = await _http.GetAsync(HisBaseUrl + "/charge/unpaid?outpatientNo=" + Uri.EscapeDataString(outpatientNo));
            resp.EnsureSuccessStatusCode();
            var json = await resp.Content.ReadAsStringAsync();
            return ParseItems(json);
        }

        private static List<FeeItem> ParseItems(string json)
        {
            var list = new List<FeeItem>();
            // 为了不引入第三方 JSON 库，这里只做最简单的解析
            foreach (var part in json.Split(new[] { "{\"itemCode\"" }, StringSplitOptions.RemoveEmptyEntries))
            {
                if (!part.Contains("amount")) continue;
                var item = new FeeItem();
                item.ItemCode = Between(part, "\":\"", "\"");
                item.ItemName = Between(part, "\"itemName\":\"", "\"");
                decimal.TryParse(Between(part, "\"amount\":", ","), out var amt);
                item.Amount = amt;
                item.InsuranceCovered = part.Contains("\"insurance\":true");
                list.Add(item);
            }
            return list;
        }

        private static string Between(string s, string a, string b)
        {
            int i = s.IndexOf(a, StringComparison.Ordinal);
            if (i < 0) return "";
            i += a.Length;
            int j = s.IndexOf(b, i, StringComparison.Ordinal);
            return j < 0 ? s.Substring(i) : s.Substring(i, j - i);
        }

        public decimal SelfPayTotal(IEnumerable<FeeItem> items)
        {
            decimal total = 0;
            foreach (var it in items)
            {
                if (!it.InsuranceCovered) total += it.Amount;
            }
            return total;
        }

        private static string Mac(string payload)
        {
            using (var h = new HMACSHA256(Encoding.UTF8.GetBytes(TerminalKey)))
            {
                var bytes = h.ComputeHash(Encoding.UTF8.GetBytes(payload));
                return BitConverter.ToString(bytes).Replace("-", "").Substring(0, 16);
            }
        }

        public async Task<string> PayAsync(string cardNo, decimal amount, string orderNo)
        {
            string payload = string.Format("T={0}|C={1}|A={2:0.00}|O={3}", TerminalNo, cardNo, amount, orderNo);
            string packet = payload + "|M=" + Mac(payload) + "\n";
            using (var client = new TcpClient())
            {
                await client.ConnectAsync(UnionPayHost, UnionPayPort);
                var stream = client.GetStream();
                var data = Encoding.ASCII.GetBytes(packet);
                await stream.WriteAsync(data, 0, data.Length);
                var buf = new byte[512];
                int n = await stream.ReadAsync(buf, 0, buf.Length);
                return Encoding.ASCII.GetString(buf, 0, n).Trim();
            }
        }

        public async Task<bool> SelfTestAsync()
        {
            var reply = await PayAsync(TestCardNo, 0.01m, "SELFTEST" + DateTime.Now.ToString("HHmmss"));
            return reply.StartsWith("00");
        }
    }
}
