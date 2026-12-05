@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
rem ===============================================================
rem 营业厅受理终端开机初始化（终端镜像 JY-HALL-WIN10-2026.03 内置）
rem 彭晓峰 2026-03：映射营业厅资料共享、检查读卡器驱动、同步时间
rem ===============================================================
setlocal enabledelayedexpansion

set FS=\\fs01.corp.jiuyu-telecom.example
set SHARE=%FS%\hall-share
set USER=JIUYU\svc_hall
set PASS=Svc#Hall2025
set LOCALADMIN=hall_admin
set LOCALPW=Hall@2026
set TMS=10.131.70.10
set LOG=C:\ProgramData\JyHall\init.log

if not exist C:\ProgramData\JyHall mkdir C:\ProgramData\JyHall
echo [%date% %time%] 开机初始化开始 >> %LOG%

rem 1. 同步时间（营业厅网段 NTP 经终端管理系统转发）
w32tm /config /manualpeerlist:%TMS% /syncfromflags:manual /update >nul
w32tm /resync >nul
echo [%date% %time%] 时间同步完成 >> %LOG%

rem 2. 映射营业厅资料共享到 Z:
net use Z: /delete /y >nul 2>&1
net use Z: %SHARE% %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo [%date% %time%] 映射共享失败 >> %LOG%
) else (
    echo [%date% %time%] 已映射 Z: >> %LOG%
)

rem 3. 检查读卡器驱动，缺失时以本地管理员身份静默安装
if not exist C:\Windows\System32\sdtapi.dll (
    echo [%date% %time%] 读卡器驱动缺失，开始安装 >> %LOG%
    runas /savecred /user:%COMPUTERNAME%\%LOCALADMIN% "Z:\drivers\idcard_reader_setup.exe /S"
)

rem 4. 检查 CRM 营业客户端版本
set CRMVER=
for /f "tokens=2 delims==" %%a in ('findstr /b "Version=" "C:\Program Files\JyCRM\client.ini"') do set CRMVER=%%a
if not "!CRMVER!"=="8.6.2" (
    echo [%date% %time%] CRM 客户端版本 !CRMVER! 需要升级 >> %LOG%
    start "" "Z:\crm\JyCRM_8.6.2_setup.exe" /silent
)

rem 5. 清理高拍仪临时照片（实名制要求不得在终端留存证件照片）
if exist C:\GPY\temp (
    del /q /f C:\GPY\temp\*.jpg >nul 2>&1
    echo [%date% %time%] 已清理高拍仪临时照片 >> %LOG%
)

rem 6. 上报终端状态到终端管理系统
for /f "tokens=2 delims=:" %%m in ('getmac /fo list ^| findstr "物理地址"') do set MAC=%%m
powershell -NoProfile -Command "Invoke-RestMethod -Method Post -Uri https://%TMS%:8443/api/heartbeat -Body @{mac='%MAC%';host='%COMPUTERNAME%'}" >nul 2>&1
echo [%date% %time%] 心跳已上报 >> %LOG%

rem 7. 检查票据打印机与高拍仪是否在线
set PRN_OK=0
for /f "tokens=*" %%p in ('wmic printer where "Name like '%%%%票据%%%%'" get WorkOffline /value ^| findstr "="') do (
    if /i "%%p"=="WorkOffline=FALSE" set PRN_OK=1
)
if "!PRN_OK!"=="0" (
    echo [%date% %time%] 票据打印机离线 >> %LOG%
    msg * "票据打印机离线，请检查 USB 连接后重启终端"
)
if not exist C:\GPY\GpyCap.exe (
    echo [%date% %time%] 高拍仪程序缺失 >> %LOG%
    xcopy /e /y /q Z:\drivers\gpy C:\GPY\ >nul
)

rem 8. 清理浏览器缓存（网上营业厅代客办理后不留登录状态）
del /q /f /s "%LOCALAPPDATA%\Microsoft\Edge\User Data\Default\Cache\*" >nul 2>&1
del /q /f "%LOCALAPPDATA%\Microsoft\Edge\User Data\Default\Cookies" >nul 2>&1
echo [%date% %time%] 已清理浏览器缓存 >> %LOG%

rem 9. 保留最近 30 天日志
forfiles /p C:\ProgramData\JyHall /m *.log /d -30 /c "cmd /c del @path" >nul 2>&1

rem 10. 打开 CRM 营业客户端
start "" "C:\Program Files\JyCRM\JyCRM.exe"

echo [%date% %time%] 开机初始化结束 >> %LOG%
endlocal
exit /b 0

rem ---------------------------------------------------------------
rem 说明：
rem 1. 本脚本由组策略在开机时以 SYSTEM 运行
rem 2. svc_hall 为营业厅共享只读服务账号，口令与终端管理系统同步更换
rem 3. hall_admin 口令首次开机由终端管理代理随机化，代理未上线时保持镜像默认值
rem 4. 读卡器驱动版本 3.2.1，与人像比对 SDK 4.0 配套
rem 5. 日志保留 30 天，由终端管理代理定期回收
rem 6. 有问题联系 IT 支撑中心桌面运维彭晓峰
rem 7. 代理点终端同样使用本脚本，但不映射 Z: 盘
rem ---------------------------------------------------------------
