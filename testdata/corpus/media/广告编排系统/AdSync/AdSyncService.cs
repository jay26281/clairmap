// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
using System;
using System.Collections.Generic;
using System.Data.SqlClient;
using System.IO;
using System.Net.Http;
using System.Text;
using System.Threading;

namespace Yangsheng.Ads.Sync
{
    /// <summary>
    /// 广告编排系统 → 播控：每 10 分钟把次日已确认的广告串推送到播控广告队列。
    /// 晨曦广告驻场开发 2025 年交付，广告部符嘉怡负责日常核对。
    /// </summary>
    public class AdSyncService
    {
        private const string AdsConn =
            "Server=10.91.20.81,1433;Database=ADSDB;User Id=ads_admin;Password=Adv#Sched2023;";
        private const string PlayoutImport = "http://10.91.10.21:8090/playlist/import";
        private const string PlayoutUser = "playadmin";
        private const string PlayoutPass = "Ys#Play2022";

        private static readonly HttpClient Http = new HttpClient { Timeout = TimeSpan.FromSeconds(20) };

        public class AdBreak
        {
            public string BreakId;
            public string Channel;
            public DateTime StartAt;
            public int Seconds;
            public List<string> Spots = new List<string>();
        }

        public static void Main(string[] args)
        {
            var svc = new AdSyncService();
            while (true)
            {
                try
                {
                    int n = svc.SyncOnce(DateTime.Today.AddDays(1));
                    Log("推送广告串 " + n + " 条");
                }
                catch (Exception ex)
                {
                    Log("同步失败：" + ex.Message);
                }
                Thread.Sleep(TimeSpan.FromMinutes(10));
            }
        }

        public int SyncOnce(DateTime day)
        {
            var breaks = LoadBreaks(day);
            int pushed = 0;
            foreach (var b in breaks)
            {
                if (Push(b))
                {
                    pushed++;
                }
            }
            return pushed;
        }

        private List<AdBreak> LoadBreaks(DateTime day)
        {
            var result = new Dictionary<string, AdBreak>();
            using (var conn = new SqlConnection(AdsConn))
            using (var cmd = new SqlCommand(
                "SELECT b.break_id, b.channel, b.start_at, b.seconds, s.spot_id FROM ad_break b " +
                "JOIN ad_spot s ON s.break_id = b.break_id WHERE b.play_date = @d AND b.status = 'CONFIRMED' " +
                "ORDER BY b.start_at, s.seq", conn))
            {
                cmd.Parameters.AddWithValue("@d", day.Date);
                conn.Open();
                using (var r = cmd.ExecuteReader())
                {
                    while (r.Read())
                    {
                        string id = r.GetString(0);
                        if (!result.ContainsKey(id))
                        {
                            result[id] = new AdBreak
                            {
                                BreakId = id, Channel = r.GetString(1), StartAt = r.GetDateTime(2), Seconds = r.GetInt32(3)
                            };
                        }
                        result[id].Spots.Add(r.GetString(4));
                    }
                }
            }
            return new List<AdBreak>(result.Values);
        }

        private bool Push(AdBreak b)
        {
            var json = "{\"breakId\":\"" + b.BreakId + "\",\"channel\":\"" + b.Channel + "\",\"start\":\"" +
                       b.StartAt.ToString("yyyy-MM-ddTHH:mm:ss") + "\",\"spots\":[\"" + string.Join("\",\"", b.Spots) + "\"]}";
            var req = new HttpRequestMessage(HttpMethod.Post, PlayoutImport);
            var basic = Convert.ToBase64String(Encoding.ASCII.GetBytes(PlayoutUser + ":" + PlayoutPass));
            req.Headers.Add("Authorization", "Basic " + basic);
            req.Content = new StringContent(json, Encoding.UTF8, "application/json");
            var resp = Http.SendAsync(req).Result;
            return resp.IsSuccessStatusCode;
        }

        private static void Log(string msg)
        {
            File.AppendAllText(@"D:\AdSync\logs\sync.log", DateTime.Now.ToString("s") + " " + msg + Environment.NewLine);
        }
    }
}
