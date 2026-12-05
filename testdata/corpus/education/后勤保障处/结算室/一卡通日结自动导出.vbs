' 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
' 一卡通结算室：每天 07:00 自动登录管理后台并导出前一天的商户日结报表
' 黄晓丽 2025-03，按后勤保障处要求每天上班前把报表放到共享目录
Option Explicit

Const ADMIN_URL = "http://10.111.30.10:8080/cardadmin/login"
Const REPORT_URL = "http://10.111.30.10:8080/cardadmin/report/daily?fmt=xls&day="
Const LOGIN_USER = "jiesuan01"
Const LOGIN_PASS = "js123456"
Const SAVE_DIR = "\\fs01.linlan-ut.example\后勤保障处\一卡通日结\"
Const LOG_FILE = "C:\EcardTools\daily_export.log"

Dim fso, http, shell, dayStr, cookie, body, stream, target

Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")

Sub WriteLog(msg)
    Dim f
    Set f = fso.OpenTextFile(LOG_FILE, 8, True)
    f.WriteLine Now() & "  " & msg
    f.Close
End Sub

Function Pad2(n)
    If n < 10 Then
        Pad2 = "0" & n
    Else
        Pad2 = CStr(n)
    End If
End Function

Function Yesterday()
    Dim d
    d = DateAdd("d", -1, Date())
    Yesterday = Year(d) & Pad2(Month(d)) & Pad2(Day(d))
End Function

Function Login()
    Set http = CreateObject("MSXML2.ServerXMLHTTP.6.0")
    http.Open "POST", ADMIN_URL, False
    http.setRequestHeader "Content-Type", "application/x-www-form-urlencoded"
    http.send "username=" & LOGIN_USER & "&password=" & LOGIN_PASS
    If http.Status <> 200 And http.Status <> 302 Then
        WriteLog "登录失败 HTTP " & http.Status
        Login = ""
        Exit Function
    End If
    Login = http.getResponseHeader("Set-Cookie")
End Function

Function Download(cookieStr, dayValue)
    Set http = CreateObject("MSXML2.ServerXMLHTTP.6.0")
    http.Open "GET", REPORT_URL & dayValue, False
    http.setRequestHeader "Cookie", cookieStr
    http.send
    If http.Status <> 200 Then
        WriteLog "下载报表失败 HTTP " & http.Status
        Download = False
        Exit Function
    End If
    Set stream = CreateObject("ADODB.Stream")
    stream.Type = 1
    stream.Open
    stream.Write http.responseBody
    target = SAVE_DIR & "商户日结_" & dayValue & ".xls"
    stream.SaveToFile target, 2
    stream.Close
    Download = True
End Function

WriteLog "开始导出"
dayStr = Yesterday()
cookie = Login()
If cookie = "" Then
    WriteLog "未能登录一卡通管理后台，结束"
    WScript.Quit 1
End If
If Download(cookie, dayStr) Then
    WriteLog "已保存 " & target
Else
    WriteLog "导出失败，请手工登录后台导出"
End If

If Weekday(Date()) = 2 Then
    WriteLog "周一：同时导出上周汇总"
    Dim k
    For k = 2 To 7
        Call Download(cookie, Year(DateAdd("d", -k, Date())) & Pad2(Month(DateAdd("d", -k, Date()))) & Pad2(Day(DateAdd("d", -k, Date()))))
    Next
End If

Set stream = Nothing
Set http = Nothing
Set fso = Nothing
Set shell = Nothing
WriteLog "结束"
