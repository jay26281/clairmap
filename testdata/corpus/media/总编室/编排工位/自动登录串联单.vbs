' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' 总编室编排工位：每天开机自动登录串联单系统并打开当天播出单审核页
' 鞠明月 2026-05 提需求，乔一帆写
Option Explicit

Const RUNDOWN_URL = "https://rundown.yangsheng-media.example/login"
Const LOGIN_USER = "zbs_bianpai"
Const LOGIN_PASS = "Bp2026"
Const LOG_PATH = "C:\Bianpai\autologin.log"

Dim shell, fso, ie, waited

Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

Sub WriteLog(msg)
    Dim f
    If Not fso.FolderExists("C:\Bianpai") Then
        fso.CreateFolder "C:\Bianpai"
    End If
    Set f = fso.OpenTextFile(LOG_PATH, 8, True)
    f.WriteLine Now() & " " & msg
    f.Close
End Sub

Function WaitReady(browser, seconds)
    Dim i
    WaitReady = False
    For i = 1 To seconds * 2
        If Not browser.Busy And browser.ReadyState = 4 Then
            WaitReady = True
            Exit Function
        End If
        WScript.Sleep 500
    Next
End Function

Function NetworkOk()
    Dim exec, out
    Set exec = shell.Exec("ping -n 1 -w 1000 rundown.yangsheng-media.example")
    out = exec.StdOut.ReadAll()
    NetworkOk = (InStr(out, "TTL=") > 0)
End Function

WriteLog "开始自动登录串联单系统"
If Not NetworkOk() Then
    WriteLog "网络不通，30 秒后重试"
    WScript.Sleep 30000
    If Not NetworkOk() Then
        WriteLog "网络仍不通，放弃"
        WScript.Quit 1
    End If
End If

Set ie = CreateObject("InternetExplorer.Application")
ie.Visible = True
ie.Navigate RUNDOWN_URL

If Not WaitReady(ie, 30) Then
    WriteLog "登录页加载超时"
    MsgBox "串联单系统打不开，请联系技术中心", vbExclamation, "自动登录"
    WScript.Quit 1
End If

On Error Resume Next
ie.Document.getElementById("username").Value = LOGIN_USER
ie.Document.getElementById("password").Value = LOGIN_PASS
ie.Document.getElementById("loginBtn").Click
If Err.Number <> 0 Then
    WriteLog "填写登录表单失败：" & Err.Description
    Err.Clear
End If
On Error GoTo 0

WScript.Sleep 3000
If Not WaitReady(ie, 30) Then
    WriteLog "登录后页面加载超时"
End If

Dim today
today = Year(Now()) & "-" & Right("0" & Month(Now()), 2) & "-" & Right("0" & Day(Now()), 2)
ie.Navigate "https://rundown.yangsheng-media.example/review/playlist?channel=YSWS&date=" & today
WaitReady ie, 30
WriteLog "已打开 " & today & " 卫视播出单审核页"

' 节假日额外打开国庆专题编排页
If Month(Now()) = 10 And Day(Now()) <= 7 Then
    shell.Run "iexplore.exe https://rundown.yangsheng-media.example/special/national-day-2026", 1, False
    WriteLog "国庆期间，已打开专题编排页"
End If

' 每周一清理日志
If Weekday(Now()) = 2 Then
    If fso.FileExists(LOG_PATH) Then
        If fso.GetFile(LOG_PATH).Size > 1048576 Then
            fso.DeleteFile LOG_PATH
        End If
    End If
End If

Set ie = Nothing
Set fso = Nothing
Set shell = Nothing
