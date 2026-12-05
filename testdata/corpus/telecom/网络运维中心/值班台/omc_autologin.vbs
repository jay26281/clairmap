' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' OMC 网管客户端自动登录（网管中心值班台 NOC-PC01～PC04）
' 潘振宇 2026-02：交接班时客户端经常被锁，改为开机自动登录共用账号
Option Explicit

Const OMC_EXE = "C:\Program Files\OmcClient\OmcClient.exe"
Const OMC_SERVER = "172.22.10.15"
Const OMC_USER = "omcadmin"
Const OMC_PASS = "Omc@2024"
Const LOG_FILE = "C:\NOC\omc_autologin.log"
Const MAX_WAIT = 60

Dim shell, fso, started, i

Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

Sub WriteLog(msg)
    Dim f
    Set f = fso.OpenTextFile(LOG_FILE, 8, True)
    f.WriteLine Now() & " " & msg
    f.Close
End Sub

Function IsRunning(name)
    Dim wmi, procs
    Set wmi = GetObject("winmgmts:\\.\root\cimv2")
    Set procs = wmi.ExecQuery("select * from Win32_Process where Name='" & name & "'")
    IsRunning = (procs.Count > 0)
End Function

Function PingOk(host)
    Dim rc
    rc = shell.Run("ping -n 1 -w 1000 " & host, 0, True)
    PingOk = (rc = 0)
End Function

WriteLog "开始"

If Not PingOk(OMC_SERVER) Then
    WriteLog "OMC 服务器 " & OMC_SERVER & " 不通，退出"
    WScript.Quit 1
End If

If IsRunning("OmcClient.exe") Then
    WriteLog "客户端已在运行"
    WScript.Quit 0
End If

shell.Run """" & OMC_EXE & """ -server " & OMC_SERVER, 1, False
started = False
For i = 1 To MAX_WAIT
    WScript.Sleep 1000
    If shell.AppActivate("OMC 登录") Then
        started = True
        Exit For
    End If
Next

If Not started Then
    WriteLog "登录窗口未出现"
    WScript.Quit 2
End If

WScript.Sleep 500
shell.SendKeys OMC_USER
shell.SendKeys "{TAB}"
WScript.Sleep 200
shell.SendKeys OMC_PASS
shell.SendKeys "{ENTER}"
WriteLog "已发送登录信息"

WScript.Sleep 8000
If shell.AppActivate("无线与传输网管") Then
    WriteLog "登录成功"
    shell.SendKeys "%V"
    WScript.Sleep 300
    shell.SendKeys "A"
    WriteLog "已打开当前告警视图"
Else
    WriteLog "登录可能失败，请人工检查"
End If

' 交接班提醒：每 12 小时弹窗一次
Dim h
h = Hour(Now())
If h = 8 Or h = 20 Then
    MsgBox "请值班长核对 OMC 未清除告警并填写交接班记录", 64, "交接班提醒"
End If

' 清理 7 天前的自动登录日志
Dim logFile
If fso.FileExists(LOG_FILE) Then
    Set logFile = fso.GetFile(LOG_FILE)
    If logFile.Size > 1048576 Then
        fso.DeleteFile LOG_FILE, True
        WriteLog "日志超过 1MB，已重建"
    End If
End If

Set fso = Nothing
Set shell = Nothing
WriteLog "结束"
