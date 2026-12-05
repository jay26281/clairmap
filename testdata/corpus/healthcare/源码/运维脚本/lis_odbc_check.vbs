' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' lis_odbc_check.vbs —— 检验科夜班用：检查 LIS 数据库连通性与结果回传是否积压
' 彭宇 2022-11 编写，夜班技师双击运行即可；检查通过显示“LIS 正常”，否则提示联系信息科值班室（分机 8021）
Option Explicit

Const ADO_OPEN_FORWARD_ONLY = 0
Const ADO_LOCK_READ_ONLY = 1
Const MAX_PENDING = 30
Const MAX_DELAY_MINUTES = 20

Dim connStr, conn, rs, sql, msg, pending, lastResult, delayMin
connStr = "Provider=SQLOLEDB;Data Source=10.121.20.31,1433;Initial Catalog=LISDB;User ID=sa;Password=Lis@2022;"

Function OpenConn()
    On Error Resume Next
    Set conn = CreateObject("ADODB.Connection")
    conn.ConnectionTimeout = 8
    conn.Open connStr
    If Err.Number <> 0 Then
        OpenConn = False
        msg = "无法连接 LIS 数据库：" & Err.Description
        Err.Clear
    Else
        OpenConn = True
    End If
    On Error GoTo 0
End Function

Function QueryScalar(querySql)
    Dim r
    Set r = CreateObject("ADODB.Recordset")
    r.Open querySql, conn, ADO_OPEN_FORWARD_ONLY, ADO_LOCK_READ_ONLY
    If r.EOF Then
        QueryScalar = Null
    Else
        QueryScalar = r.Fields(0).Value
    End If
    r.Close
End Function

Function PendingResultCount()
    ' 仪器已出结果但还没有审核回传的条数
    sql = "select count(*) from inst_result where status = 'N' and recv_time > dateadd(hour, -6, getdate())"
    PendingResultCount = CLng(QueryScalar(sql))
End Function

Function MinutesSinceLastResult()
    sql = "select datediff(minute, max(recv_time), getdate()) from inst_result"
    Dim v
    v = QueryScalar(sql)
    If IsNull(v) Then
        MinutesSinceLastResult = 9999
    Else
        MinutesSinceLastResult = CLng(v)
    End If
End Function

Sub WriteLog(text)
    Dim fso, f
    Set fso = CreateObject("Scripting.FileSystemObject")
    Set f = fso.OpenTextFile("D:\labcheck\check.log", 8, True)
    f.WriteLine Now & "  " & text
    f.Close
End Sub

If Not OpenConn() Then
    WriteLog msg
    MsgBox msg & vbCrLf & "请联系信息科值班室（分机 8021）。", vbCritical, "LIS 连通性检查"
    WScript.Quit 2
End If

pending = PendingResultCount()
delayMin = MinutesSinceLastResult()
msg = "LIS 数据库连接正常。" & vbCrLf & "未审核回传结果：" & pending & " 条" & vbCrLf & "距最近一条仪器结果：" & delayMin & " 分钟"

' 危急值通知是否超时：超过 10 分钟仍未通知临床的，单独列出
Function UnnotifiedCritical()
    sql = "select count(*) from critical_notice where notified = 0 and report_time < dateadd(minute, -10, getdate())"
    UnnotifiedCritical = CLng(QueryScalar(sql))
End Function

' 当天标本接收量，用来判断是不是整条前处理线没有扫码
Function TodaySamples()
    sql = "select count(*) from lab_sample where recv_time >= convert(varchar(10), getdate(), 120)"
    TodaySamples = CLng(QueryScalar(sql))
End Function

Dim criticalLate, samplesToday
criticalLate = UnnotifiedCritical()
samplesToday = TodaySamples()
msg = msg & vbCrLf & "今日已接收标本：" & samplesToday & " 份"
If criticalLate > 0 Then
    msg = msg & vbCrLf & "警告：有 " & criticalLate & " 条危急值超过 10 分钟未通知临床，请立即处理。"
    WriteLog "危急值超时未通知：" & criticalLate
End If

If pending > MAX_PENDING Then
    msg = msg & vbCrLf & "提示：待审核结果偏多，请检查审核岗位是否在岗。"
End If
If delayMin > MAX_DELAY_MINUTES And Hour(Now) >= 8 And Hour(Now) < 22 Then
    msg = msg & vbCrLf & "提示：仪器长时间没有结果上传，请检查仪器串口桥接程序是否运行。"
End If

WriteLog Replace(msg, vbCrLf, " | ")
MsgBox msg, vbInformation, "LIS 连通性检查"
conn.Close
Set conn = Nothing
