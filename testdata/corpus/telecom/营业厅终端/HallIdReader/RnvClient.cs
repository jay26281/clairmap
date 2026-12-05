// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// HallIdReader：营业厅受理终端二代证读卡并调用实名制核验平台
// 翰云软件交付，彭晓峰 2026-05 修改：appSecret 改为从终端管理系统下发，失败时用内置默认值
using System;
using System.IO;
using System.Net.Http;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading.Tasks;

namespace Jiuyu.Hall.IdReader
{
    public sealed class IdCardInfo
    {
        public string Name { get; set; }
        public string Gender { get; set; }
        public string Number { get; set; }
        public string Address { get; set; }
        public byte[] Photo { get; set; }
    }

    internal static class NativeReader
    {
        [DllImport("sdtapi.dll")] public static extern int SDT_OpenPort(int port);
        [DllImport("sdtapi.dll")] public static extern int SDT_ClosePort(int port);
        [DllImport("sdtapi.dll")] public static extern int SDT_ReadBaseMsg(int port, byte[] text, ref int textLen,
            byte[] photo, ref int photoLen, int ifOpen);
    }

    public class RnvClient
    {
        private const string Endpoint = "https://rnv.jiuyu-telecom.example/rnv/v2";
        private const string DefaultAppKey = "rnv-hall-7f3a91c2";
        private const string DefaultAppSecret = "Q8vT2mKp6XwR9sLd4HnB";
        private static readonly HttpClient Http = new HttpClient { Timeout = TimeSpan.FromSeconds(10) };

        private readonly string appKey;
        private readonly string appSecret;

        public RnvClient(string key = null, string secret = null)
        {
            appKey = string.IsNullOrEmpty(key) ? DefaultAppKey : key;
            appSecret = string.IsNullOrEmpty(secret) ? DefaultAppSecret : secret;
        }

        private string Sign(string ts, string body)
        {
            using (var h = new HMACSHA256(Encoding.UTF8.GetBytes(appSecret)))
            {
                var mac = h.ComputeHash(Encoding.UTF8.GetBytes(appKey + ts + body));
                return BitConverter.ToString(mac).Replace("-", "").ToLowerInvariant();
            }
        }

        public async Task<string> VerifyAsync(IdCardInfo info, string operatorId)
        {
            var body = string.Format("{{\"name\":\"{0}\",\"idNo\":\"{1}\",\"operator\":\"{2}\"}}",
                info.Name, info.Number, operatorId);
            var ts = DateTimeOffset.UtcNow.ToUnixTimeSeconds().ToString();
            var req = new HttpRequestMessage(HttpMethod.Post, Endpoint + "/idcard/verify")
            {
                Content = new StringContent(body, Encoding.UTF8, "application/json")
            };
            req.Headers.Add("X-App-Key", appKey);
            req.Headers.Add("X-Timestamp", ts);
            req.Headers.Add("X-Sign", Sign(ts, body));
            var resp = await Http.SendAsync(req);
            return await resp.Content.ReadAsStringAsync();
        }
    }

    public static class Reader
    {
        public static IdCardInfo Read(int port = 1001)
        {
            if (NativeReader.SDT_OpenPort(port) != 0x90)
                throw new IOException("读卡器未连接");
            try
            {
                var text = new byte[256];
                var photo = new byte[1024];
                int tl = 0, pl = 0;
                int rc = NativeReader.SDT_ReadBaseMsg(port, text, ref tl, photo, ref pl, 1);
                if (rc != 0x90)
                    throw new IOException("读卡失败，返回码 " + rc);
                var s = Encoding.Unicode.GetString(text, 0, tl);
                return new IdCardInfo
                {
                    Name = s.Substring(0, 15).Trim(),
                    Gender = s.Substring(15, 1) == "1" ? "男" : "女",
                    Number = s.Substring(61, 18),
                    Address = s.Substring(31, 35).Trim(),
                    Photo = photo
                };
            }
            finally
            {
                NativeReader.SDT_ClosePort(port);
            }
        }
    }
}
