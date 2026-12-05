' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' AutoGuiTai.vbs —— 营业部柜台客户端自动登录（营业部自建，未经信息技术部审核）
' 放在柜台终端“启动”文件夹，开机后自动输入柜员号和口令
Option Explicit

Const CLIENT_EXE = "C:\CGSEC\GuiTai\GuiTai.exe"
Const TELLER_ID = "guitai"
Const TELLER_PWD = "Gt123456"
Const WAIT_START_MS = 8000
Const WAIT_STEP_MS = 600
Const MAX_RETRY = 3

Dim sh, fso, logFile, i, ok
Set sh = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
Set logFile = fso.OpenTextFile(sh.ExpandEnvironmentStrings("%TEMP%") & "\autoguitai.log", 8, True)

Sub WriteLog(msg)
    logFile.WriteLine Now() & " " & msg
End Sub

Function IsRunning(exeName)
    Dim wmi, procs
    Set wmi = GetObject("winmgmts:")
    Set procs = wmi.ExecQuery("select * from Win32_Process where Name='" & exeName & "'")
    IsRunning = (procs.Count > 0)
End Function

Function WaitWindow(title, timeoutMs)
    Dim t
    t = 0
    Do While t < timeoutMs
        If sh.AppActivate(title) Then
            WaitWindow = True
            Exit Function
        End If
        WScript.Sleep 500
        t = t + 500
    Loop
    WaitWindow = False
End Function

Sub TypeLogin()
    sh.SendKeys "{HOME}+{END}{DEL}"
    sh.SendKeys TELLER_ID
    WScript.Sleep WAIT_STEP_MS
    sh.SendKeys "{TAB}"
    sh.SendKeys TELLER_PWD
    WScript.Sleep WAIT_STEP_MS
    sh.SendKeys "{ENTER}"
End Sub

WriteLog "启动自动登录"
If Not fso.FileExists(CLIENT_EXE) Then
    WriteLog "找不到柜台客户端：" & CLIENT_EXE
    WScript.Quit 1
End If

If Not IsRunning("GuiTai.exe") Then
    sh.Run """" & CLIENT_EXE & """", 1, False
    WScript.Sleep WAIT_START_MS
End If

ok = False
For i = 1 To MAX_RETRY
    If WaitWindow("澄观证券柜台系统 - 登录", 15000) Then
        TypeLogin
        WScript.Sleep 3000
        If sh.AppActivate("澄观证券柜台系统 - 主界面") Then
            ok = True
            Exit For
        End If
        WriteLog "第 " & i & " 次登录未进入主界面"
    Else
        WriteLog "第 " & i & " 次未找到登录窗口"
    End If
Next

If ok Then
    WriteLog "登录成功"
Else
    WriteLog "自动登录失败，请手工登录"
    MsgBox "柜台系统自动登录失败，请手工登录或联系营业部运维。", vbExclamation, "自动登录"
End If

' 下班自动锁屏：18:30 以后若客户端仍在运行则锁定工作站
If Hour(Now()) >= 18 And Minute(Now()) >= 30 Then
    If IsRunning("GuiTai.exe") Then
        sh.Run "rundll32.exe user32.dll,LockWorkStation", 0, False
        WriteLog "已锁定工作站"
    End If
End If

' 清理三天前的日志行（文件超过 1MB 时重建）
If fso.GetFile(sh.ExpandEnvironmentStrings("%TEMP%") & "\autoguitai.log").Size > 1048576 Then
    logFile.Close
    fso.DeleteFile sh.ExpandEnvironmentStrings("%TEMP%") & "\autoguitai.log"
    Set logFile = fso.OpenTextFile(sh.ExpandEnvironmentStrings("%TEMP%") & "\autoguitai.log", 8, True)
    WriteLog "日志已重建"
End If

logFile.Close
Set logFile = Nothing
Set fso = Nothing
Set sh = Nothing
