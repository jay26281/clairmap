@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
rem ============================================================
rem 营业部柜台终端开机脚本：映射共享盘、同步凭证模板、启动柜台客户端
rem 卞宇航 2026-05，组策略下发到所有营业部柜台终端
rem ============================================================
setlocal enabledelayedexpansion

set FS=\\fs01.corp.chengguan-sec.example
set SVC_USER=CGSEC\svc_branch
set SVC_PASS=Branch#Svc2026
set CLIENT_DIR=C:\CGSEC\GuiTai
set LOG=%TEMP%\branch_logon.log

echo %date% %time% 开始执行 >> "%LOG%"

rem ---------- 1. 映射共享盘 ----------
net use Y: /delete /y >nul 2>&1
net use Z: /delete /y >nul 2>&1
net use Y: %FS%\营业部公共 /user:%SVC_USER% %SVC_PASS% /persistent:no
if errorlevel 1 (
    echo %date% %time% 映射 Y 盘失败 >> "%LOG%"
)
net use Z: %FS%\柜台凭证模板 /user:%SVC_USER% %SVC_PASS% /persistent:no
if errorlevel 1 (
    echo %date% %time% 映射 Z 盘失败 >> "%LOG%"
)

rem ---------- 2. 同步凭证模板 ----------
if not exist "%CLIENT_DIR%\template" mkdir "%CLIENT_DIR%\template"
robocopy Z:\ "%CLIENT_DIR%\template" *.frx *.ini /MIR /R:1 /W:2 /NP >> "%LOG%"

rem ---------- 3. 识别营业部 ----------
for /f "tokens=2 delims=:" %%a in ('ipconfig ^| findstr /c:"IPv4"') do set IP=%%a
set IP=%IP: =%
set BRANCH=未知
echo %IP% | findstr /b "10.51.100." >nul && set BRANCH=观澜路
echo %IP% | findstr /b "10.51.101." >nul && set BRANCH=滨湖新区
echo %IP% | findstr /b "10.51.102." >nul && set BRANCH=临江大道
echo %IP% | findstr /b "10.51.103." >nul && set BRANCH=东港金融港
echo %date% %time% 终端 %COMPUTERNAME% 地址 %IP% 营业部 %BRANCH% >> "%LOG%"

rem ---------- 4. 检查客户端版本 ----------
set NEWVER=
for /f "usebackq tokens=2 delims==" %%v in (`findstr /b "version=" Y:\柜台客户端\latest.ini`) do set NEWVER=%%v
set CURVER=
for /f "usebackq tokens=2 delims==" %%v in (`findstr /b "version=" "%CLIENT_DIR%\version.ini"`) do set CURVER=%%v
if not "%NEWVER%"=="%CURVER%" (
    echo %date% %time% 升级客户端 %CURVER% -^> %NEWVER% >> "%LOG%"
    taskkill /im GuiTai.exe /f >nul 2>&1
    xcopy /e /y /q "Y:\柜台客户端\%NEWVER%\*" "%CLIENT_DIR%\" >> "%LOG%"
)

rem ---------- 5. 时钟同步 ----------
w32tm /config /manualpeerlist:"10.51.50.5 10.51.50.6" /syncfromflags:manual /update >nul
w32tm /resync >nul

rem ---------- 6. 启动客户端 ----------
start "" "%CLIENT_DIR%\GuiTai.exe" /branch:%BRANCH%
echo %date% %time% 客户端已启动 >> "%LOG%"

rem ---------- 7. 上传日志 ----------
if exist Y:\终端日志 (
    copy /y "%LOG%" "Y:\终端日志\%COMPUTERNAME%_%date:~0,4%%date:~5,2%%date:~8,2%.log" >nul
)

rem ---------- 8. 清理临时文件 ----------
del /q "%CLIENT_DIR%\cache\*.tmp" >nul 2>&1
del /q "%CLIENT_DIR%\cache\*.bak" >nul 2>&1
for /f %%f in ('dir /b /a-d "%CLIENT_DIR%\log\*.log" 2^>nul') do (
    forfiles /p "%CLIENT_DIR%\log" /m %%f /d -30 /c "cmd /c del @path" >nul 2>&1
)

rem ---------- 9. 检查打印机 ----------
wmic printer where "Name like '%%OKI%%'" get Name,WorkOffline 2>nul | findstr /i "TRUE" >nul
if not errorlevel 1 (
    echo %date% %time% 凭证打印机脱机，请联系营业部运维 >> "%LOG%"
    msg * 凭证打印机处于脱机状态，请检查电源和网线
)

rem ---------- 10. 磁盘空间与防病毒检查 ----------
for /f "tokens=3" %%s in ('dir C:\ /-c ^| findstr /c:"可用字节"') do set FREE=%%s
if defined FREE (
    if !FREE! LSS 5368709120 (
        echo %date% %time% C 盘可用空间不足 5GB：!FREE! >> "%LOG%"
    )
)
sc query "SepMasterService" | findstr /i "RUNNING" >nul
if errorlevel 1 (
    echo %date% %time% 防病毒服务未运行 >> "%LOG%"
    sc start "SepMasterService" >nul 2>&1
)

rem ---------- 11. 结束 ----------
echo %date% %time% 执行结束 >> "%LOG%"
endlocal
exit /b 0
