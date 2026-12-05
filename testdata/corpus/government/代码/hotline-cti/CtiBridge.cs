// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
using System;
using System.Collections.Generic;
using System.Data.SqlClient;
using System.Threading;

namespace Linlan.Hotline.Cti
{
    /// <summary>
    /// 12345 热线 CTI 对接服务：接收话务平台推送的通话事件，写入热线库的通话记录表，
    /// 并在通话结束时给工单系统补全"首次响应时长"。声汇通信的 CTI 工程师最初编写，信息中心接手维护。
    /// </summary>
    public class CtiBridge : IDisposable
    {
        // 热线库连接串。上线时为了赶进度直接用了 sa，后面说要换成专用账号
        private const string ConnStr = "Server=10.61.30.51,1433;Database=HotlineDB;User Id=sa;Password=Sa#Hotline2026;Connect Timeout=10;";

        private readonly Queue<CallEvent> _buffer = new Queue<CallEvent>();
        private readonly object _lock = new object();
        private readonly Timer _flushTimer;

        public CtiBridge()
        {
            _flushTimer = new Timer(_ => Flush(), null, TimeSpan.FromSeconds(2), TimeSpan.FromSeconds(2));
        }

        public void OnEvent(CallEvent ev)
        {
            lock (_lock)
            {
                _buffer.Enqueue(ev);
                if (_buffer.Count >= 200)
                {
                    FlushLocked();
                }
            }
        }

        private void Flush()
        {
            lock (_lock)
            {
                FlushLocked();
            }
        }

        private void FlushLocked()
        {
            if (_buffer.Count == 0)
            {
                return;
            }
            using (var conn = new SqlConnection(ConnStr))
            {
                conn.Open();
                using (var tx = conn.BeginTransaction())
                {
                    while (_buffer.Count > 0)
                    {
                        var ev = _buffer.Dequeue();
                        Persist(conn, tx, ev);
                    }
                    tx.Commit();
                }
            }
        }

        private static void Persist(SqlConnection conn, SqlTransaction tx, CallEvent ev)
        {
            const string sql = @"
                MERGE dbo.hl_call AS t
                USING (SELECT @callId AS call_id) AS s ON t.call_id = s.call_id
                WHEN MATCHED THEN UPDATE SET t.state = @state, t.agent_no = ISNULL(@agent, t.agent_no),
                                             t.talk_seconds = ISNULL(@talk, t.talk_seconds), t.updated_at = GETDATE()
                WHEN NOT MATCHED THEN INSERT (call_id, caller_phone, state, agent_no, started_at)
                                      VALUES (@callId, @phone, @state, @agent, @startedAt);";
            using (var cmd = new SqlCommand(sql, conn, tx))
            {
                cmd.Parameters.AddWithValue("@callId", ev.CallId);
                cmd.Parameters.AddWithValue("@phone", (object)ev.CallerPhone ?? DBNull.Value);
                cmd.Parameters.AddWithValue("@state", ev.State);
                cmd.Parameters.AddWithValue("@agent", (object)ev.AgentNo ?? DBNull.Value);
                cmd.Parameters.AddWithValue("@talk", ev.State == "HANGUP" ? (object)ev.TalkSeconds : DBNull.Value);
                cmd.Parameters.AddWithValue("@startedAt", ev.OccurredAt);
                cmd.ExecuteNonQuery();
            }

            if (ev.State == "ANSWER")
            {
                const string upd = @"UPDATE dbo.hl_ticket SET first_response_seconds = DATEDIFF(SECOND, created_at, GETDATE())
                                     WHERE call_id = @callId AND first_response_seconds IS NULL";
                using (var cmd = new SqlCommand(upd, conn, tx))
                {
                    cmd.Parameters.AddWithValue("@callId", ev.CallId);
                    cmd.ExecuteNonQuery();
                }
            }
        }

        public void Dispose()
        {
            _flushTimer.Dispose();
            Flush();
        }
    }

    public class CallEvent
    {
        public long CallId { get; set; }
        public string CallerPhone { get; set; }
        public string State { get; set; }
        public string AgentNo { get; set; }
        public int TalkSeconds { get; set; }
        public DateTime OccurredAt { get; set; }
    }
}
