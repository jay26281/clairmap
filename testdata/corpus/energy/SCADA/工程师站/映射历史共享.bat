@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
rem 映射历史数据共享与组态备份目录（工程师站开机启动）
rem 澜拓电力 实施 2025-11；钱勇 2026-03 增加组态备份
setlocal enabledelayedexpansion

set FS=\\fs01.corp.kunyu-energy.example
set HIS_SHARE=%FS%\scada-his
set CFG_SHARE=%FS%\dcs-config
set USER=KUNYU\svc_scada
set PASS=Svc#Scada2020
set LOG=C:\ProgramData\KyScada\map.log

echo %date% %time% 开始映射 >> "%LOG%"

net use H: /delete /y >nul 2>&1
net use K: /delete /y >nul 2>&1

net use H: "%HIS_SHARE%" %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo %date% %time% 映射 H: 失败 >> "%LOG%"
    goto retry
)

:mapk
net use K: "%CFG_SHARE%" %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo %date% %time% 映射 K: 失败 >> "%LOG%"
)
goto backup

:retry
set /a TRIES=0
:loop
set /a TRIES+=1
ping -n 6 127.0.0.1 >nul
net use H: "%HIS_SHARE%" %PASS% /user:%USER% /persistent:no
if not errorlevel 1 goto mapk
if !TRIES! lss 5 goto loop
echo %date% %time% 多次重试仍失败 >> "%LOG%"
goto end

:backup
rem 每周一备份组态
for /f "tokens=1" %%d in ('powershell -NoProfile -Command "(Get-Date).DayOfWeek.value__"') do set DOW=%%d
if not "%DOW%"=="1" goto end

set SRC=D:\Project\Unit1
set STAMP=%date:~0,4%%date:~5,2%%date:~8,2%
set DST=K:\cj-dcs-es01\%STAMP%

if not exist "%SRC%" (
    echo %date% %time% 组态目录不存在 >> "%LOG%"
    goto end
)
mkdir "%DST%" >nul 2>&1
robocopy "%SRC%" "%DST%" /E /R:2 /W:5 /NP /LOG+:"%LOG%"
if %errorlevel% geq 8 (
    echo %date% %time% 组态备份失败 >> "%LOG%"
) else (
    echo %date% %time% 组态备份完成 >> "%LOG%"
)

rem 清理 8 周前的备份
forfiles /p "K:\cj-dcs-es01" /d -56 /c "cmd /c if @isdir==TRUE rd /s /q @path" >nul 2>&1

:end
rem 记录本机信息，便于排查
echo %date% %time% 主机 %COMPUTERNAME% 用户 %USERNAME% >> "%LOG%"
ipconfig | findstr /c:"IPv4" >> "%LOG%"
net use >> "%LOG%"
if exist H:\ (
    echo %date% %time% H: 可用 >> "%LOG%"
) else (
    echo %date% %time% H: 不可用 >> "%LOG%"
)
if exist K:\ (
    echo %date% %time% K: 可用 >> "%LOG%"
) else (
    echo %date% %time% K: 不可用 >> "%LOG%"
)
echo %date% %time% 结束 >> "%LOG%"
endlocal
exit /b 0

rem ---------------------------------------------------------------
rem 说明：
rem 1. svc_scada 为域服务账号，口令不过期
rem 2. 工程师站不能访问互联网，本脚本只连文件服务器
rem 3. 如需手工执行，请以管理员身份运行
rem 4. 组态备份目录按日期命名，保留 8 周
rem 5. 出现映射失败时检查 fs01 是否可 ping 通
rem 6. 映射盘符 H: 为历史数据，K: 为组态备份
rem 7. 日志位置 C:\ProgramData\KyScada\map.log
rem 8. 有问题联系信息中心值班 0517-8261066
rem ---------------------------------------------------------------
