' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' 客服工单系统自动登录（坐席电脑开机自启）
' 由“坐席电脑初始化.bat”复制到公共桌面。双十一期间为减少坐席登录排队临时启用，活动结束后删除。
' 维护：卜子健
Option Explicit

Dim shell, ie, fso, logFile, url, user, pass, waitCount, pcName

Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

url = "https://kefu.pengyu-tech.example/login"
pcName = shell.ExpandEnvironmentStrings("%COMPUTERNAME%")
' 坐席账号按电脑名后三位：KF-PC-137 → kf0137
user = "kf0" & Right(pcName, 3)
pass = "Kefu@123456"

Sub WriteLog(msg)
    Dim f
    If Not fso.FolderExists("C:\kefu") Then fso.CreateFolder "C:\kefu"
    Set f = fso.OpenTextFile("C:\kefu\autologin.log", 8, True)
    f.WriteLine Now & " " & msg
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

Sub FillAndSubmit(doc)
    Dim u, p, btn
    Set u = doc.getElementById("username")
    Set p = doc.getElementById("password")
    Set btn = doc.getElementById("loginBtn")
    If u Is Nothing Or p Is Nothing Or btn Is Nothing Then
        WriteLog "登录页元素未找到，可能页面已改版"
        Exit Sub
    End If
    u.value = user
    p.value = pass
    btn.click
    WriteLog "已提交登录 " & user
End Sub

' 双十一活动结束后自动失效，避免脚本长期留在坐席电脑上
If Date > DateSerial(2026, 11, 20) Then
    WriteLog "自动登录已过期，请改为手工登录"
    shell.Popup "工单自动登录已于 11 月 20 日停用，请手工登录。", 5, "客服工单系统", 64
    WScript.Quit 0
End If

' 等网络就绪
waitCount = 0
Do While waitCount < 30
    If shell.Run("ping -n 1 -w 1000 10.81.20.41", 0, True) = 0 Then Exit Do
    waitCount = waitCount + 1
    WScript.Sleep 2000
Loop
If waitCount >= 30 Then
    WriteLog "网络不可达，放弃自动登录"
    WScript.Quit 1
End If

Set ie = CreateObject("InternetExplorer.Application")
ie.Visible = True
ie.Navigate url
If Not WaitReady(ie, 30) Then
    WriteLog "登录页加载超时"
    WScript.Quit 2
End If

FillAndSubmit ie.Document

If WaitReady(ie, 20) Then
    If InStr(ie.LocationURL, "/workbench") > 0 Then
        WriteLog "登录成功，进入工作台"
    Else
        WriteLog "登录后未进入工作台：" & ie.LocationURL
    End If
End If

' 最大化窗口
shell.AppActivate "客服工单系统"
WScript.Sleep 300
shell.SendKeys "% x"

Set ie = Nothing
Set shell = Nothing
Set fso = Nothing
