' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' 自动登录两票系统并打开当天工作票列表（运行部值班电脑）
' 武超 2026-05，按值长要求每班开班自动打开
Option Explicit

Const TICKET_URL = "https://tickets.kunyu-energy.example/login"
Const LIST_URL = "https://tickets.kunyu-energy.example/tickets/today"
Const LOGIN_USER = "yxb_duty"
Const LOGIN_PASS = "Duty2026"
Const WAIT_MS = 1500

Dim shell, fso, logFile, i, ok
Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

Sub WriteLog(msg)
    Dim f
    Set f = fso.OpenTextFile("C:\Duty\autologin.log", 8, True)
    f.WriteLine Now() & " " & msg
    f.Close
End Sub

Function BrowserReady()
    BrowserReady = shell.AppActivate("两票管理系统")
End Function

Sub TypeText(s)
    Dim k
    For k = 1 To Len(s)
        Dim ch
        ch = Mid(s, k, 1)
        Select Case ch
            Case "#", "+", "^", "%", "~", "(", ")", "{", "}", "[", "]"
                shell.SendKeys "{" & ch & "}"
            Case Else
                shell.SendKeys ch
        End Select
    Next
End Sub

WriteLog "开始自动登录"
shell.Run "msedge.exe --new-window " & TICKET_URL, 1, False
WScript.Sleep WAIT_MS * 3

ok = False
For i = 1 To 10
    If BrowserReady() Then
        ok = True
        Exit For
    End If
    WScript.Sleep WAIT_MS
Next

If Not ok Then
    WriteLog "浏览器窗口未就绪，退出"
    WScript.Quit 1
End If

WScript.Sleep WAIT_MS
TypeText LOGIN_USER
shell.SendKeys "{TAB}"
WScript.Sleep 300
TypeText LOGIN_PASS
shell.SendKeys "{ENTER}"
WScript.Sleep WAIT_MS * 2

shell.Run "msedge.exe " & LIST_URL, 1, False
WScript.Sleep WAIT_MS
WriteLog "已打开当天工作票列表"

' 交接班前 10 分钟提醒
Dim h, m
h = Hour(Now())
m = Minute(Now())
If (h = 7 Or h = 15 Or h = 23) And m >= 50 Then
    shell.Popup "距离交接班还有 10 分钟，请检查未终结的工作票。", 10, "两票提醒", 64
End If

' 记录本次登录用到的电脑名，便于值长核对
Dim net
Set net = CreateObject("WScript.Network")
WriteLog "电脑名 " & net.ComputerName & "，系统账号 " & net.UserName
Set net = Nothing

' 每周日清理日志
If Weekday(Now()) = 1 Then
    If fso.FileExists("C:\Duty\autologin.log") Then
        Dim lf
        Set lf = fso.GetFile("C:\Duty\autologin.log")
        If lf.Size > 1048576 Then
            lf.Delete
        End If
    End If
End If

Set fso = Nothing
Set shell = Nothing
WriteLog "结束"
