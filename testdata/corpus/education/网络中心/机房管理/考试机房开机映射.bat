@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
rem ===============================================================
rem  考试机房开机映射共享与还原检查（A503 / A505 机房，共 120 台）
rem  唐浩然 2024-09 编写，2026-09 修改共享路径
rem  由组策略“计算机启动脚本”调用，以本地 SYSTEM 运行
rem ===============================================================
setlocal enabledelayedexpansion

set FS=\\fs01.linlan-ut.example
set USER=LUT\svc_exam
set PASS=Exam#Svc2024
set LOG=C:\ProgramData\LutLab\map.log
set SHARE_EXAM=%FS%\exam$
set SHARE_SOFT=%FS%\labsoft$

if not exist C:\ProgramData\LutLab mkdir C:\ProgramData\LutLab
echo [%date% %time%] 开机映射开始 %COMPUTERNAME% >> "%LOG%"

rem ---- 检查与文件服务器的连通性 ----
ping -n 2 fs01.linlan-ut.example > nul
if errorlevel 1 (
    echo [%date% %time%] 文件服务器不可达，30 秒后重试 >> "%LOG%"
    timeout /t 30 /nobreak > nul
    ping -n 2 fs01.linlan-ut.example > nul
    if errorlevel 1 (
        echo [%date% %time%] 第二次仍不可达，放弃映射 >> "%LOG%"
        goto :restore
    )
)

rem ---- 清理旧映射 ----
net use X: /delete /y > nul 2>&1
net use Y: /delete /y > nul 2>&1

rem ---- 映射考试资料与实验软件 ----
net use X: %SHARE_EXAM% %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo [%date% %time%] X: 映射失败 >> "%LOG%"
) else (
    echo [%date% %time%] X: 映射成功 >> "%LOG%"
)
net use Y: %SHARE_SOFT% %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo [%date% %time%] Y: 映射失败 >> "%LOG%"
) else (
    echo [%date% %time%] Y: 映射成功 >> "%LOG%"
)

rem ---- 考试模式：禁用 USB 存储与无线网卡 ----
if exist X:\mode\exam.flag (
    echo [%date% %time%] 考试模式开启 >> "%LOG%"
    reg add HKLM\SYSTEM\CurrentControlSet\Services\USBSTOR /v Start /t REG_DWORD /d 4 /f > nul
    netsh interface set interface name="WLAN" admin=disabled > nul 2>&1
) else (
    reg add HKLM\SYSTEM\CurrentControlSet\Services\USBSTOR /v Start /t REG_DWORD /d 3 /f > nul
)

:restore
rem ---- 还原卡状态检查 ----
if exist "C:\Program Files\LabRestore\status.exe" (
    "C:\Program Files\LabRestore\status.exe" /q > "%TEMP%\restore.txt"
    findstr /i "protected" "%TEMP%\restore.txt" > nul
    if errorlevel 1 (
        echo [%date% %time%] 警告：还原保护未开启 >> "%LOG%"
    ) else (
        echo [%date% %time%] 还原保护正常 >> "%LOG%"
    )
)

rem ---- 同步时间 ----
w32tm /resync /nowait > nul 2>&1

echo [%date% %time%] 开机映射结束 >> "%LOG%"
endlocal
exit /b 0

rem ---------------------------------------------------------------
rem  说明：
rem  1. svc_exam 只对 exam$、labsoft$ 两个共享有只读权限
rem  2. 考试前一天由教务处在 exam$\mode 下放置 exam.flag
rem  3. 考试结束后删除 exam.flag，下次开机自动恢复 USB
rem  4. 机房电脑每天 22:30 自动关机，第二天开机自动还原
rem  5. 出现映射失败时先检查 fs01 是否可 ping 通
rem  6. 日志位置 C:\ProgramData\LutLab\map.log
rem  7. 有问题联系网络中心服务电话 0573-88901199
rem  8. 新增机房时把机器加入“考试机房”安全组即可自动应用本脚本
rem  9. 修改本脚本后须在 A503 讲台机上先测试再推送
rem 10. 共享 exam$ 在考试周只读，平时由教务处负责更新
rem 11. 本脚本不处理打印机映射，打印机由组策略首选项单独下发
rem ---------------------------------------------------------------
