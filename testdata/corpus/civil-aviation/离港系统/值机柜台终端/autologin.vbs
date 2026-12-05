' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' 值机柜台终端开机自动登录离港客户端（放在启动文件夹，云衡航信驻场 2023 年配置）
' 早班 04:30 开柜前自动登录，省去柜台员工输入共用账号
Option Explicit

Const CKI_EXE = "C:\CUPPS\CkiClient.exe"
Const FRONTEND = "10.101.50.11"
Const LOGIN_USER = "ckiop"
Const LOGIN_PASS = "Ckiop#2022"
Const LOG_FILE = "C:\CUPPS\autologin.log"

Dim shell, fso
Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

Sub WriteLog(msg)
    Dim f
    Set f = fso.OpenTextFile(LOG_FILE, 8, True)
    f.WriteLine Now() & " " & msg
    f.Close
    Set f = Nothing
End Sub

Function Reachable(host)
    Dim wmi, ping, p
    Set wmi = GetObject("winmgmts:root\cimv2")
    Set ping = wmi.ExecQuery("select * from Win32_PingStatus where address = '" & host & "'")
    Reachable = False
    For Each p In ping
        If Not IsNull(p.StatusCode) Then
            If p.StatusCode = 0 Then Reachable = True
        End If
    Next
    Set ping = Nothing
    Set wmi = Nothing
End Function

WriteLog "开始"

' 等前置机可达，最多 5 分钟
Dim i
For i = 1 To 30
    If Reachable(FRONTEND) Then Exit For
    WScript.Sleep 10000
Next
If Not Reachable(FRONTEND) Then
    WriteLog "前置机 " & FRONTEND & " 不可达，退出"
    shell.Popup "无法连接离港前置机，请联系信息技术部离港值班。", 30, "离港客户端", 48
    WScript.Quit 1
End If

' 已经在运行就不再启动
Dim wmi2, procs
Set wmi2 = GetObject("winmgmts:root\cimv2")
Set procs = wmi2.ExecQuery("select * from Win32_Process where Name = 'CkiClient.exe'")
If procs.Count > 0 Then
    WriteLog "客户端已在运行"
    WScript.Quit 0
End If

shell.Run """" & CKI_EXE & """ /server=" & FRONTEND, 1, False
WScript.Sleep 8000
shell.AppActivate "离港值机"
WScript.Sleep 500
shell.SendKeys LOGIN_USER
shell.SendKeys "{TAB}"
shell.SendKeys LOGIN_PASS
shell.SendKeys "{ENTER}"
WriteLog "已用 " & LOGIN_USER & " 自动登录"

' 记录柜台号与当前 Windows 账号，便于地服核对
Dim net
Set net = CreateObject("WScript.Network")
WriteLog "柜台 " & net.ComputerName & "，Windows 账号 " & net.UserName
Set net = Nothing

' 早班提醒检查登机牌纸
Dim h
h = Hour(Now())
If h >= 4 And h < 6 Then
    shell.Popup "早班开柜：请检查登机牌纸和行李牌余量，首班 QY1201 06:50 起飞。", 15, "开柜提醒", 64
End If

' 日志超过 1 MB 时清空
If fso.FileExists(LOG_FILE) Then
    If fso.GetFile(LOG_FILE).Size > 1048576 Then
        fso.DeleteFile LOG_FILE
    End If
End If

Set procs = Nothing
Set wmi2 = Nothing
Set fso = Nothing
Set shell = Nothing
