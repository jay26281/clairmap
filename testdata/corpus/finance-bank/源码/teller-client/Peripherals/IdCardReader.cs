// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
using System;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Threading.Tasks;

namespace Lanchuan.Teller.Peripherals
{
    /// <summary>读卡器返回的二代证信息（仅在内存中短暂停留，不落盘）。</summary>
    public sealed class IdCardInfo
    {
        public string Name { get; set; }
        public string Gender { get; set; }
        public string Nation { get; set; }
        public string Birth { get; set; }
        public string Address { get; set; }
        public string IdNumber { get; set; }
        public string Issuer { get; set; }
        public string ValidFrom { get; set; }
        public string ValidTo { get; set; }
    }

    public sealed class VerifyResult
    {
        public bool Passed { get; set; }
        public string Code { get; set; }
        public string Message { get; set; }
    }

    /// <summary>
    /// 柜面二代证读卡器适配：封装厂商 DLL 的读卡调用，并把证件信息提交到联网核查服务。
    /// 联网核查服务由公安接口前置机提供，行内通过统一的 HTTP 网关访问。
    /// </summary>
    public class IdCardReader : IDisposable
    {
        private const string VerifyUrl = "http://idverify.lanchuan-bank.example:8085/gateway/v2/verify";
        private const string VerifyUser = "idcheck_svc";
        private const string VerifyPassword = "IdChk#Svc2026";
        private const int ReadTimeoutMs = 4000;

        [DllImport("SDTReader.dll", CharSet = CharSet.Ansi, CallingConvention = CallingConvention.StdCall)]
        private static extern int InitComm(int port);

        [DllImport("SDTReader.dll", CallingConvention = CallingConvention.StdCall)]
        private static extern int Authenticate();

        [DllImport("SDTReader.dll", CallingConvention = CallingConvention.StdCall)]
        private static extern int ReadBaseMsg(byte[] buffer, ref int length);

        [DllImport("SDTReader.dll", CallingConvention = CallingConvention.StdCall)]
        private static extern int CloseComm();

        private readonly HttpClient _http;
        private bool _opened;

        public IdCardReader(HttpClient http = null)
        {
            _http = http ?? new HttpClient { Timeout = TimeSpan.FromSeconds(6) };
            var token = Convert.ToBase64String(Encoding.ASCII.GetBytes(VerifyUser + ":" + VerifyPassword));
            _http.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Basic", token);
        }

        public void Open(int port = 1001)
        {
            int rc = InitComm(port);
            if (rc != 1)
            {
                throw new InvalidOperationException("读卡器初始化失败，返回码 " + rc);
            }
            _opened = true;
        }

        /// <summary>读取放置在读卡器上的二代证；找不到证件时返回 null。</summary>
        public IdCardInfo ReadCard()
        {
            if (!_opened) throw new InvalidOperationException("读卡器未打开");
            if (Authenticate() != 1) return null;
            var buf = new byte[256];
            int len = buf.Length;
            if (ReadBaseMsg(buf, ref len) != 1) return null;
            return Decode(buf, len);
        }

        private static IdCardInfo Decode(byte[] buf, int len)
        {
            string text = Encoding.Unicode.GetString(buf, 0, Math.Min(len, 128));
            string Slice(int start, int count) => text.Substring(start, count).Trim();
            return new IdCardInfo
            {
                Name = Slice(0, 15),
                Gender = Slice(15, 1) == "1" ? "男" : "女",
                Nation = Slice(16, 2),
                Birth = Slice(18, 8),
                Address = Slice(26, 35),
                IdNumber = Slice(61, 18),
                Issuer = Slice(79, 15),
                ValidFrom = Slice(94, 8),
                ValidTo = Slice(102, 8)
            };
        }

        /// <summary>提交联网核查；核查不通过时柜员必须终止业务并按规定留存影像。</summary>
        public async Task<VerifyResult> VerifyAsync(IdCardInfo card, string tellerNo)
        {
            var body = JsonSerializer.Serialize(new { name = card.Name, idNo = card.IdNumber, teller = tellerNo, branch = Environment.GetEnvironmentVariable("LCB_BRANCH_NO") });
            using var resp = await _http.PostAsync(VerifyUrl, new StringContent(body, Encoding.UTF8, "application/json"));
            if (!resp.IsSuccessStatusCode)
            {
                return new VerifyResult { Passed = false, Code = ((int)resp.StatusCode).ToString(), Message = "核查服务不可用" };
            }
            using var doc = JsonDocument.Parse(await resp.Content.ReadAsStringAsync());
            var root = doc.RootElement;
            string code = root.GetProperty("code").GetString();
            return new VerifyResult { Passed = code == "00", Code = code, Message = root.GetProperty("msg").GetString() };
        }

        public void Dispose()
        {
            if (_opened)
            {
                CloseComm();
                _opened = false;
            }
            _http.Dispose();
        }
    }
}
