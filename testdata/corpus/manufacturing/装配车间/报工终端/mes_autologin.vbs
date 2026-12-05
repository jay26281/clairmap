' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' 报工终端开机自动登录 MES 报工页面（L2 线 ST01-ST12）
' 闫晓峰 2026-09 切换期临时方案，正式方案为按工位分配账号
Option Explicit

Const MES_URL = "https://mes.hengjun-equip.example/station/login"
Const STATION_USER = "l2-shared"
Const STATION_PASS = "L2st#Share26"
Const WAIT_MS = 1500
Const RETRY = 5

Dim sh, ie, i, ok, station, logPath, fso, logf

Set sh = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
station = sh.ExpandEnvironmentStrings("%COMPUTERNAME%")
logPath = "C:\HjMes\autologin.log"

Sub WriteLog(msg)
    On Error Resume Next
    Set logf = fso.OpenTextFile(logPath, 8, True)
    logf.WriteLine Now & " " & station & " " & msg
    logf.Close
End Sub

Function WaitReady(browser)
    Dim n
    n = 0
    Do While browser.Busy Or browser.ReadyState <> 4
        WScript.Sleep 300
        n = n + 1
        If n > 60 Then
            WaitReady = False
            Exit Function
        End If
    Loop
    WaitReady = True
End Function

WriteLog "开始自动登录"
ok = False
For i = 1 To RETRY
    On Error Resume Next
    Set ie = CreateObject("InternetExplorer.Application")
    ie.Visible = True
    ie.FullScreen = True
    ie.Navigate MES_URL
    If WaitReady(ie) Then
        ie.Document.getElementById("username").Value = STATION_USER
        ie.Document.getElementById("password").Value = STATION_PASS
        ie.Document.getElementById("station").Value = station
        ie.Document.getElementById("btnLogin").Click
        WScript.Sleep WAIT_MS
        If WaitReady(ie) Then
            If InStr(ie.LocationURL, "/station/report") > 0 Then
                ok = True
            End If
        End If
    End If
    If ok Then Exit For
    WriteLog "第 " & i & " 次登录失败，重试"
    ie.Quit
    Set ie = Nothing
    WScript.Sleep 5000
    On Error GoTo 0
Next

If ok Then
    WriteLog "登录成功"
Else
    WriteLog "登录失败，已重试 " & RETRY & " 次"
    sh.Popup "MES 报工页面登录失败，请联系班长或智能制造部值班。", 30, "报工终端", 48
End If

' 每 30 分钟检查一次页面是否掉线
Do While ok
    WScript.Sleep 1800000
    On Error Resume Next
    If InStr(ie.LocationURL, "/station/login") > 0 Then
        WriteLog "检测到掉线，重新登录"
        ie.Document.getElementById("username").Value = STATION_USER
        ie.Document.getElementById("password").Value = STATION_PASS
        ie.Document.getElementById("btnLogin").Click
    End If
    On Error GoTo 0
Loop

' 维护说明
' 1. 终端开机后由启动文件夹快捷方式调用本脚本
' 2. 共享账号仅限切换期使用，10 月底停用
' 3. 日志在 C:\HjMes\autologin.log
' 4. 修改口令后需同步更新全部 12 台终端
