' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' upload_ej.vbs —— ATM 电子日志每日上传
' 部署在各区域 ATM 前置机，计划任务每天 02:00 运行。
' 作用：把 D:\EJ\<日期>\ 下前一日的 .ej 文件通过 FTP 上传到总行电子日志服务器，
'       上传成功后在本地重命名为 .done，45 天后由清理脚本删除。
Option Explicit

Const FTP_HOST = "10.12.31.20"
Const FTP_USER = "ejup"
Const FTP_PASS = "EjUp#Atm2026"
Const REMOTE_DIR = "/ej/daily/"
Const LOCAL_ROOT = "D:\EJ\"
Const KEEP_DAYS = 45

Dim fso, shell, logFile
Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")
Set logFile = fso.OpenTextFile(LOCAL_ROOT & "upload.log", 8, True)

Sub Log(msg)
    logFile.WriteLine Year(Now) & "-" & Right("0" & Month(Now), 2) & "-" & Right("0" & Day(Now), 2) & " " & FormatDateTime(Now, 4) & " " & msg
End Sub

Function YesterdayFolder()
    Dim d
    d = DateAdd("d", -1, Date)
    YesterdayFolder = LOCAL_ROOT & Year(d) & Right("0" & Month(d), 2) & Right("0" & Day(d), 2) & "\"
End Function

' 生成 ftp.exe 脚本文件。ftp.exe 不支持命令行传口令，只能通过 -s 脚本。
Function BuildFtpScript(folder)
    Dim scriptPath, ts, f
    scriptPath = shell.ExpandEnvironmentStrings("%TEMP%") & "\ej_ftp.txt"
    Set ts = fso.CreateTextFile(scriptPath, True)
    ts.WriteLine "open " & FTP_HOST
    ts.WriteLine FTP_USER
    ts.WriteLine FTP_PASS
    ts.WriteLine "binary"
    ts.WriteLine "cd " & REMOTE_DIR
    For Each f In fso.GetFolder(folder).Files
        If LCase(fso.GetExtensionName(f.Name)) = "ej" Then
            ts.WriteLine "put """ & f.Path & """ " & f.Name
        End If
    Next
    ts.WriteLine "bye"
    ts.Close
    BuildFtpScript = scriptPath
End Function

Sub MarkDone(folder)
    Dim f
    For Each f In fso.GetFolder(folder).Files
        If LCase(fso.GetExtensionName(f.Name)) = "ej" Then
            f.Name = f.Name & ".done"
        End If
    Next
End Sub

Sub CleanOld()
    Dim sub1
    For Each sub1 In fso.GetFolder(LOCAL_ROOT).SubFolders
        If DateDiff("d", sub1.DateLastModified, Now) > KEEP_DAYS Then
            Log "清理过期目录 " & sub1.Name
            sub1.Delete True
        End If
    Next
End Sub

Dim folder, script, rc
folder = YesterdayFolder()
If Not fso.FolderExists(folder) Then
    Log "没有找到目录 " & folder & "，今日无需上传"
Else
    script = BuildFtpScript(folder)
    rc = shell.Run("ftp.exe -n -s:""" & script & """", 0, True)
    fso.DeleteFile script, True
    If rc = 0 Then
        MarkDone folder
        Log "上传完成 " & folder
    Else
        Log "上传失败 rc=" & rc & " 目录 " & folder
    End If
End If
CleanOld
logFile.Close
