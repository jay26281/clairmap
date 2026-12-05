@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
rem 工程师站开机映射工程备份盘与 PLC 程序库（设备动力部 阮俊杰 2026-04）
rem 放在 C:\ProgramData\HjEng\startup\map_eng.bat，由计划任务在登录时运行
setlocal

set FS=\\fs01.corp.hengjun-equip.example
set USER=HENGJUN\svc_engbak
set PASS=Svc#EngBak2020
set LOG=C:\ProgramData\HjEng\map.log

echo %date% %time% 开始映射 >> "%LOG%"

net use P: /delete /y >nul 2>&1
net use Q: /delete /y >nul 2>&1

net use P: %FS%\设备动力部\PLC程序库 %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo %date% %time% P: 映射失败 >> "%LOG%"
) else (
    echo %date% %time% P: 映射成功 >> "%LOG%"
)

net use Q: %FS%\设备动力部\HMI工程备份 %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo %date% %time% Q: 映射失败 >> "%LOG%"
) else (
    echo %date% %time% Q: 映射成功 >> "%LOG%"
)

rem 每周一把本机工程目录备份到 Q:
for /f %%d in ('powershell -NoProfile -Command "(Get-Date).DayOfWeek"') do set DOW=%%d
if /i "%DOW%"=="Monday" (
    echo %date% %time% 周一备份工程目录 >> "%LOG%"
    robocopy D:\Projects Q:\%COMPUTERNAME% /MIR /R:1 /W:5 /NP /LOG+:"%LOG%"
)

rem 检查盘符
if exist P:\ (
    echo %date% %time% P: 可用 >> "%LOG%"
) else (
    echo %date% %time% P: 不可用 >> "%LOG%"
)
if exist Q:\ (
    echo %date% %time% Q: 可用 >> "%LOG%"
) else (
    echo %date% %time% Q: 不可用 >> "%LOG%"
)

rem 检查 PLC 程序库版本文件
if exist P:\L1\version.txt (
    for /f "usebackq delims=" %%v in ("P:\L1\version.txt") do echo %date% %time% L1 程序版本 %%v >> "%LOG%"
)
if exist P:\L2\version.txt (
    for /f "usebackq delims=" %%v in ("P:\L2\version.txt") do echo %date% %time% L2 程序版本 %%v >> "%LOG%"
)

rem 校时：工程师站时间与 PLC 时间不一致会导致报警记录错乱
w32tm /resync /nowait >nul 2>&1
if errorlevel 1 (
    echo %date% %time% 校时失败 >> "%LOG%"
) else (
    echo %date% %time% 校时完成 >> "%LOG%"
)

rem 清理 30 天前的本地临时工程文件
forfiles /p D:\Projects\_tmp /s /m *.* /d -30 /c "cmd /c del /q @path" >nul 2>&1
echo %date% %time% 临时文件清理完成 >> "%LOG%"

rem 日志超过 5 MB 时轮转
for %%f in ("%LOG%") do set LOGSIZE=%%~zf
if %LOGSIZE% GTR 5242880 (
    move /y "%LOG%" "%LOG%.old" >nul
    echo %date% %time% 日志已轮转 > "%LOG%"
)

rem 检查网络
ping -n 1 fs01.corp.hengjun-equip.example >nul
if errorlevel 1 (
    echo %date% %time% 文件服务器不可达 >> "%LOG%"
)

echo %date% %time% 结束 >> "%LOG%"
endlocal
exit /b 0

rem ---------------------------------------------------------------
rem 说明：
rem 1. svc_engbak 为域服务账号，口令设置为永不过期
rem 2. 工程师站不允许访问互联网，只连文件服务器
rem 3. 手工执行时请用管理员身份运行
rem 4. 工程备份目录按机器名区分
rem 5. P 盘为 PLC 程序库，只读；Q 盘为 HMI 工程备份
rem 6. 映射失败先检查到 fs01 的网络
rem 7. 日志位置 C:\ProgramData\HjEng\map.log
rem 8. 有问题联系设备动力部 阮俊杰
rem 9. 程序库变更须走工程变更流程
rem 10. 本脚本不得复制到 HMI 或工位 PLC 编程器
rem ---------------------------------------------------------------
