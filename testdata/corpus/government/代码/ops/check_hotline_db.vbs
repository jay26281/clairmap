' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' 热线机房值班电脑上的数据库连通性巡检脚本
' 每 10 分钟由计划任务调用一次：检查热线库能否连接、当天工单量是否异常偏低、最近一次通话写入时间是否超过 15 分钟。
' 结果追加写入 D:\hotline_check\check.log，异常时弹出提示并写入 alert.flag 供值班人员处理。
Option Explicit

Const LOG_DIR = "D:\hotline_check\"
Const ODBC_CONN = "Driver={SQL Server};Server=10.61.30.51,1433;Database=HotlineDB;Uid=rx_app;Pwd=Rx#Mssql2026;"
Const MIN_TICKETS_BY_NOON = 150
Const MAX_CALL_GAP_MINUTES = 15

Dim fso, conn, rs, logFile, hasAlert
Set fso = CreateObject("Scripting.FileSystemObject")
hasAlert = False

Sub WriteLog(msg)
    Dim f
    If Not fso.FolderExists(LOG_DIR) Then fso.CreateFolder LOG_DIR
    Set f = fso.OpenTextFile(LOG_DIR & "check.log", 8, True)
    f.WriteLine Now & " " & msg
    f.Close
End Sub

Sub Alert(msg)
    Dim f
    hasAlert = True
    WriteLog "[告警] " & msg
    Set f = fso.CreateTextFile(LOG_DIR & "alert.flag", True)
    f.WriteLine Now & " " & msg
    f.Close
End Sub

Function QueryScalar(sql)
    Set rs = conn.Execute(sql)
    If rs.EOF Then
        QueryScalar = Null
    Else
        QueryScalar = rs.Fields(0).Value
    End If
    rs.Close
End Function

On Error Resume Next
Set conn = CreateObject("ADODB.Connection")
conn.ConnectionTimeout = 8
conn.Open ODBC_CONN
If Err.Number <> 0 Then
    Alert "无法连接热线库：" & Err.Description
    WScript.Quit 1
End If
On Error GoTo 0

Dim ticketCount, lastCall, gap
ticketCount = QueryScalar("SELECT COUNT(*) FROM dbo.hl_ticket WHERE created_at >= CONVERT(date, GETDATE())")
If Hour(Now) >= 12 And ticketCount < MIN_TICKETS_BY_NOON Then
    Alert "今日工单量偏低：" & ticketCount & " 条（中午应不少于 " & MIN_TICKETS_BY_NOON & " 条）"
End If

lastCall = QueryScalar("SELECT MAX(started_at) FROM dbo.hl_call")
If IsNull(lastCall) Then
    Alert "通话记录表为空"
Else
    gap = DateDiff("n", lastCall, Now)
    If gap > MAX_CALL_GAP_MINUTES And Hour(Now) >= 8 And Hour(Now) < 18 Then
        Alert "最近一次通话写入已过 " & gap & " 分钟，请检查 CTI 对接服务"
    End If
End If

' 最近 30 分钟有通话的坐席数：工作时间内低于 3 个说明大面积坐席掉线
Dim activeAgents, lastHangup
activeAgents = QueryScalar("SELECT COUNT(DISTINCT agent_no) FROM dbo.hl_call WHERE started_at >= DATEADD(minute, -30, GETDATE())")
If Hour(Now) >= 9 And Hour(Now) < 17 And Not IsNull(activeAgents) Then
    If activeAgents < 3 Then
        Alert "最近 30 分钟只有 " & activeAgents & " 个坐席有通话，请检查坐席客户端与话务平台"
    End If
End If

' 挂机事件的回写时间：超过 20 分钟没有回写，通常是 CTI 对接服务卡住
lastHangup = QueryScalar("SELECT MAX(updated_at) FROM dbo.hl_call WHERE state = 'HANGUP'")
If Not IsNull(lastHangup) Then
    If DateDiff("n", lastHangup, Now) > 20 And Hour(Now) >= 8 And Hour(Now) < 18 Then
        Alert "挂机事件已 " & DateDiff("n", lastHangup, Now) & " 分钟没有回写"
    End If
End If

' 日志超过 5 MB 时改名归档，只保留最近一份
If fso.FileExists(LOG_DIR & "check.log") Then
    If fso.GetFile(LOG_DIR & "check.log").Size > 5 * 1024 * 1024 Then
        If fso.FileExists(LOG_DIR & "check.old.log") Then fso.DeleteFile LOG_DIR & "check.old.log"
        fso.MoveFile LOG_DIR & "check.log", LOG_DIR & "check.old.log"
    End If
End If

If Not hasAlert Then
    WriteLog "[正常] 今日工单 " & ticketCount & " 条，最近通话 " & lastCall
    If fso.FileExists(LOG_DIR & "alert.flag") Then fso.DeleteFile LOG_DIR & "alert.flag"
End If
conn.Close
WScript.Quit 0
