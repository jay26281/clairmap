@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
rem ============================================================
rem 签派放行席终端开机脚本：映射运控共享盘、同步航行情报资料、启动气象图客户端
rem 放在 C:\OCC\startup.bat，由组策略登录脚本调用（商立群 2026-05）
rem ============================================================
setlocal enabledelayedexpansion

set SVC_USER=QIONGYI\svc_occshare
set SVC_PASS=Occ#Share2024
set SHARE_RELEASE=\\fs02.corp.qiongyi-air.example\运控中心\放行归档
set SHARE_AIS=\\fs02.corp.qiongyi-air.example\运控中心\航行情报
set LOCAL_AIS=C:\OCC\AIS
set WX_CLIENT=C:\Program Files\QyWeather\wxview.exe
set LOG=C:\OCC\logs\startup_%date:~0,4%%date:~5,2%%date:~8,2%.log

if not exist C:\OCC\logs mkdir C:\OCC\logs
echo %date% %time% 开始 >> "%LOG%"

rem ---- 1. 映射共享盘 ----
net use R: /delete /y >nul 2>&1
net use S: /delete /y >nul 2>&1
net use R: "%SHARE_RELEASE%" %SVC_PASS% /user:%SVC_USER% /persistent:no >> "%LOG%" 2>&1
if errorlevel 1 (
    echo %time% 放行归档盘映射失败 >> "%LOG%"
) else (
    echo %time% R: 放行归档盘已映射 >> "%LOG%"
)
net use S: "%SHARE_AIS%" %SVC_PASS% /user:%SVC_USER% /persistent:no >> "%LOG%" 2>&1
if errorlevel 1 (
    echo %time% 航行情报盘映射失败 >> "%LOG%"
) else (
    echo %time% S: 航行情报盘已映射 >> "%LOG%"
)

rem ---- 2. 同步航行通告与航图更新 ----
if not exist "%LOCAL_AIS%" mkdir "%LOCAL_AIS%"
robocopy S:\NOTAM "%LOCAL_AIS%\NOTAM" /MIR /R:2 /W:5 /NP /LOG+:"%LOG%" >nul
robocopy S:\CHARTS "%LOCAL_AIS%\CHARTS" /E /XO /R:2 /W:5 /NP /LOG+:"%LOG%" >nul
set /a cnt=0
for %%f in ("%LOCAL_AIS%\NOTAM\*.txt") do set /a cnt+=1
echo %time% 本地航行通告 !cnt! 份 >> "%LOG%"

rem ---- 3. 检查运控系统与 ACARS 网关连通 ----
for %%h in (10.101.30.10 10.101.30.40 10.101.30.20) do (
    ping -n 1 -w 800 %%h >nul
    if errorlevel 1 (
        echo %time% %%h 不通 >> "%LOG%"
        msg * "签派终端到 %%h 不通，请联系信息技术部值班 0573-6630718"
    ) else (
        echo %time% %%h 正常 >> "%LOG%"
    )
)

rem ---- 3b. 核对放行席打印机与时钟 ----
set PRN=OCC-PRN-03
wmic printer where "name='%PRN%'" get workoffline 2>nul | find /i "TRUE" >nul
if not errorlevel 1 (
    echo %time% 放行单打印机 %PRN% 脱机 >> "%LOG%"
    msg * "放行单打印机 %PRN% 脱机，请检查纸张或网线"
) else (
    echo %time% 放行单打印机正常 >> "%LOG%"
)
w32tm /resync /nowait >nul 2>&1
if errorlevel 1 (
    echo %time% 时钟同步失败，放行单时间以运控系统为准 >> "%LOG%"
) else (
    echo %time% 时钟已同步 >> "%LOG%"
)

rem ---- 4. 启动气象图客户端 ----
tasklist /fi "imagename eq wxview.exe" | find /i "wxview.exe" >nul
if errorlevel 1 (
    if exist "%WX_CLIENT%" (
        start "" "%WX_CLIENT%" /server=wx.qiongyi-air.example /layout=dispatch
        echo %time% 气象图客户端已启动 >> "%LOG%"
    ) else (
        echo %time% 未安装气象图客户端 >> "%LOG%"
    )
)

rem ---- 5. 清理 30 天前的日志 ----
forfiles /p C:\OCC\logs /m startup_*.log /d -30 /c "cmd /c del @path" >nul 2>&1

rem ---- 6. 当班提示 ----
for /f "tokens=1 delims=:" %%a in ("%time%") do set hh=%%a
if %hh% LSS 8 (
    echo 夜班：注意 06:30 前完成首班航班放行资料复核
) else if %hh% LSS 20 (
    echo 白班：注意 14:00 航班计划日更新
) else (
    echo 夜班：注意次日首班机组到场确认
)
echo %date% %time% 结束 >> "%LOG%"
endlocal
exit /b 0
