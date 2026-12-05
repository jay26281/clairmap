@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
chcp 936 >nul
rem ====================================================================
rem  安装网点打印机并映射共享盘（网点终端初始化第二步）
rem  运行管理部网点运营组，2026-09 版。需要以管理员身份运行。
rem  用法： 安装网点打印机与映射共享.bat 网点号（如 0103）
rem ====================================================================
setlocal enabledelayedexpansion

set BRANCH=%1
if "%BRANCH%"=="" (
    echo 请输入网点号，例如 0103
    exit /b 1
)

set PRINT_SERVER=\\print01.lanchuan-bank.example
set FILE_SERVER=\\fs01.lanchuan-bank.example
set DOMAIN_USER=LANCHUAN\svc_print
set DOMAIN_PASS=Print#Svc2026

echo [%date% %time%] 开始处理网点 %BRANCH%

rem ---- 一、先清掉旧的连接，避免凭据冲突
net use * /delete /y >nul 2>&1

rem ---- 二、连接打印服务器
net use %PRINT_SERVER%\IPC$ /user:%DOMAIN_USER% %DOMAIN_PASS% /persistent:no
if errorlevel 1 (
    echo 无法连接打印服务器，请确认网点汇聚交换机已放通 445 端口
    exit /b 2
)

rem ---- 三、按网点安装打印机（柜员终端用凭条打印机，大堂用针式打印机）
if "%BRANCH%"=="0101" goto :branch0101
if "%BRANCH%"=="0103" goto :branch0103
goto :branch_default

:branch0101
rundll32 printui.dll,PrintUIEntry /in /n"%PRINT_SERVER%\LCB0101-RECEIPT"
rundll32 printui.dll,PrintUIEntry /in /n"%PRINT_SERVER%\LCB0101-LASER01"
goto :mapshare

:branch0103
rundll32 printui.dll,PrintUIEntry /in /n"%PRINT_SERVER%\LCB0103-RECEIPT"
rundll32 printui.dll,PrintUIEntry /in /n"%PRINT_SERVER%\LCB0103-DOT01"
goto :mapshare

:branch_default
rundll32 printui.dll,PrintUIEntry /in /n"%PRINT_SERVER%\LCB%BRANCH%-RECEIPT"

:mapshare
rem ---- 四、映射共享盘：R 盘为网点公共资料，S 盘为总行下发的业务通知
net use R: %FILE_SERVER%\branch\%BRANCH% /user:%DOMAIN_USER% %DOMAIN_PASS% /persistent:yes
net use S: %FILE_SERVER%\notice /user:%DOMAIN_USER% %DOMAIN_PASS% /persistent:yes
if errorlevel 1 (
    echo 共享盘映射失败，请联系桌面运维高明
    exit /b 3
)

rem ---- 五、设置默认打印机并打印测试页
for /f "tokens=2 delims==" %%p in ('wmic printer where "name like '%%RECEIPT%%'" get name /value ^| find "="') do (
    set DEFAULT_PRN=%%p
)
if defined DEFAULT_PRN (
    rundll32 printui.dll,PrintUIEntry /y /n"!DEFAULT_PRN!"
    echo 默认打印机：!DEFAULT_PRN!
)

rem ---- 六、确认连接结果并回显
net use | find "%FILE_SERVER%"
if errorlevel 1 (
    echo 警告：未在连接列表中找到文件服务器，请重新运行本脚本
)
wmic printer get name,default | find /i "LCB%BRANCH%"
echo.

rem ---- 七、写入初始化记录
if not exist D:\init mkdir D:\init
echo %date% %time% 网点 %BRANCH% 打印机与共享盘初始化完成 >> D:\init\init.log
echo 完成。请柜员打印一页测试页确认。
endlocal
exit /b 0
