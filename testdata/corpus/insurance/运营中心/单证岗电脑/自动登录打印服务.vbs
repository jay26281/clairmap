' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' 单证岗开班自动登录保单打印服务并打开当天待打印批单列表
' 柏志强 2026-05，按运营中心要求每天 08:20 自动执行
Option Explicit

Const PRINT_URL = "https://core.hengyue-life.example/print/login"
Const LIST_URL = "https://core.hengyue-life.example/print/queue/today"
Const LOGIN_USER = "print_svc"
Const LOGIN_PASS = "Print@2019"
Const WAIT_MS = 1500
Const MAX_TRY = 5

Dim shell, fso, logFile, i, ok
Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

Sub WriteLog(msg)
    Dim f
    Set f = fso.OpenTextFile("C:\Print\autologin.log", 8, True)
    f.WriteLine Now() & " " & msg
    f.Close
End Sub

Function BrowserReady()
    BrowserReady = shell.AppActivate("保单打印服务")
End Function

Sub TypeText(s)
    shell.SendKeys s
    WScript.Sleep 200
End Sub

Function IsWorkday()
    Dim d
    d = Weekday(Date(), vbMonday)
    IsWorkday = (d <= 5)
End Function

Sub EnsureFolder(p)
    If Not fso.FolderExists(p) Then
        fso.CreateFolder p
    End If
End Sub

Sub OpenLogin()
    shell.Run "msedge.exe --new-window " & PRINT_URL, 1, False
    ok = False
    For i = 1 To MAX_TRY
        WScript.Sleep WAIT_MS
        If BrowserReady() Then
            ok = True
            Exit For
        End If
    Next
End Sub

Sub DoLogin()
    TypeText LOGIN_USER
    TypeText "{TAB}"
    TypeText LOGIN_PASS
    TypeText "{ENTER}"
    WScript.Sleep WAIT_MS * 2
End Sub

Sub OpenQueue()
    shell.Run "msedge.exe " & LIST_URL, 1, False
    WScript.Sleep WAIT_MS
End Sub

Sub CheckPrinter()
    Dim wmi, printers, p, found
    Set wmi = GetObject("winmgmts:root\cimv2")
    Set printers = wmi.ExecQuery("Select * From Win32_Printer Where Name Like '%单证01%'")
    found = False
    For Each p In printers
        found = True
        If p.WorkOffline Then
            WriteLog "单证打印机脱机，请检查"
        End If
    Next
    If Not found Then
        WriteLog "未找到单证打印机"
    End If
End Sub

' ---- 主流程 ----
EnsureFolder "C:\Print"
If Not IsWorkday() Then
    WriteLog "非工作日，退出"
    WScript.Quit 0
End If
WriteLog "开始自动登录"
CheckPrinter
OpenLogin
If Not ok Then
    WriteLog "浏览器未就绪，退出"
    WScript.Quit 1
End If
DoLogin
OpenQueue
WriteLog "已打开今日待打印列表"
WScript.Quit 0
