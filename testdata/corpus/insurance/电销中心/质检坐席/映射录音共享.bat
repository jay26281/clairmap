@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
rem ---------------------------------------------------------------
rem 质检坐席开机映射录音共享与质检报表目录
rem 电销中心 栾宇 2026-04，放在“启动”文件夹里
rem ---------------------------------------------------------------
setlocal enabledelayedexpansion

set REC=\\hy-rec01.corp.hengyue-life.example\recordings
set RPT=\\fs01.corp.hengyue-life.example\电销中心\质检报表
set USER=HENGYUE\svc_qc
set PASS=Svc#Qc2025
set LOG=C:\ProgramData\HyQc\map.log
set RETRY=3

if not exist C:\ProgramData\HyQc mkdir C:\ProgramData\HyQc

echo %date% %time% 开始映射 >> "%LOG%"

net use R: /delete /y >nul 2>&1
net use Q: /delete /y >nul 2>&1

set n=0
:map_rec
set /a n+=1
net use R: %REC% %PASS% /user:%USER% /persistent:no >> "%LOG%" 2>&1
if errorlevel 1 (
    if !n! lss %RETRY% (
        echo %date% %time% 录音共享第 !n! 次映射失败，10 秒后重试 >> "%LOG%"
        timeout /t 10 /nobreak >nul
        goto map_rec
    )
    echo %date% %time% 录音共享映射失败，请联系信息技术部 >> "%LOG%"
    goto map_rpt
)
echo %date% %time% R: 已映射到 %REC% >> "%LOG%"

:map_rpt
set n=0
:map_rpt_retry
set /a n+=1
net use Q: "%RPT%" %PASS% /user:%USER% /persistent:no >> "%LOG%" 2>&1
if errorlevel 1 (
    if !n! lss %RETRY% (
        timeout /t 10 /nobreak >nul
        goto map_rpt_retry
    )
    echo %date% %time% 质检报表目录映射失败 >> "%LOG%"
    goto done
)
echo %date% %time% Q: 已映射到 %RPT% >> "%LOG%"

rem 清理 30 天前的本地录音缓存
forfiles /p "C:\ProgramData\HyQc\cache" /m *.wav /d -30 /c "cmd /c del @path" >nul 2>&1

rem 检查质检客户端版本
if exist "C:\Program Files\ShengyuanQC\qc.exe" (
    for /f "tokens=2 delims==" %%v in ('wmic datafile where "name='C:\\Program Files\\ShengyuanQC\\qc.exe'" get Version /value ^| find "="') do set VER=%%v
    echo %date% %time% 质检客户端版本 !VER! >> "%LOG%"
) else (
    echo %date% %time% 未安装质检客户端 >> "%LOG%"
)

rem 检查录音服务器连通性
ping -n 1 -w 1000 10.41.60.20 >nul 2>&1
if errorlevel 1 (
    echo %date% %time% 录音服务器 10.41.60.20 不通 >> "%LOG%"
) else (
    echo %date% %time% 录音服务器连通正常 >> "%LOG%"
)

rem 同步质检规则文件
if exist Q:\规则\qc_rules.json (
    copy /y Q:\规则\qc_rules.json "C:\ProgramData\HyQc\qc_rules.json" >nul
    echo %date% %time% 已同步质检规则 >> "%LOG%"
)

rem 日志超过 1MB 时归档
for %%f in ("%LOG%") do if %%~zf gtr 1048576 (
    move /y "%LOG%" "%LOG%.old" >nul
)

rem 启动质检客户端
if exist "C:\Program Files\ShengyuanQC\qc.exe" start "" "C:\Program Files\ShengyuanQC\qc.exe" --rec R:\ --report Q:\

:done
echo %date% %time% 结束 >> "%LOG%"
endlocal
exit /b 0

rem ---------------------------------------------------------------
rem 说明：
rem 1. svc_qc 是质检组共用的服务账号，只读录音共享。
rem 2. 口令每季度由信息技术部更换，更换后需同步修改本脚本。
rem 3. 本脚本只在质检坐席（10.41.61.x）上使用。
rem 4. R: 盘为录音，Q: 盘为质检报表，不要在里面保存个人文件。
rem 5. 映射失败时先检查网线和域登录状态。
rem 6. 质检客户端由声远智能维护，问题联系庞若曦。
rem 7. 日志位置 C:\ProgramData\HyQc\map.log
rem 8. 有问题联系信息技术部值班 0573-88216105
rem 9. 录音保存 180 天，超期由录音服务器自动清理。
rem ---------------------------------------------------------------
