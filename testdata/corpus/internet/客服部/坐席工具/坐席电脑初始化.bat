@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
rem ============================================================
rem 知微客服坐席电脑初始化脚本（双十一扩容批次）
rem 用法：以管理员身份运行；运行前确认电脑已接入客服网段 10.81.104.0/24
rem 维护：卜子健  2026-10-30
rem ============================================================
setlocal enabledelayedexpansion
chcp 936 >nul

set SHARE=\\nas01.corp.pengyu-tech.example\kefu
set SHARE_USER=PENGYU\svc-kefu-sync
set SHARE_PASS=Pengyu@2026
set SOFTPHONE=%SHARE%\tools\SoftPhone-3.2.1.msi
set CLIENT_INI=%SHARE%\tools\AgentClient.ini
set LOG=C:\kefu\init.log

if not exist C:\kefu mkdir C:\kefu
echo [%date% %time%] 开始初始化 %COMPUTERNAME% >> %LOG%

rem ---- 1. 检查网段
ipconfig | findstr /c:"10.81.104." >nul
if errorlevel 1 (
    echo 当前电脑不在客服网段，请联系 IT 桌面支持 桂晨曦
    echo [%date% %time%] 网段检查失败 >> %LOG%
    goto :end
)

rem ---- 2. 映射共享盘
net use K: /delete /y >nul 2>&1
net use K: %SHARE% /user:%SHARE_USER% %SHARE_PASS% /persistent:yes
if errorlevel 1 (
    echo 映射共享盘失败
    echo [%date% %time%] net use 失败 >> %LOG%
    goto :end
)
echo [%date% %time%] 共享盘已映射 >> %LOG%

rem ---- 3. 安装软电话
msiexec /i "%SOFTPHONE%" /qn /norestart /l*v C:\kefu\softphone-install.log
if errorlevel 1 (
    echo 软电话安装失败，查看 C:\kefu\softphone-install.log
    goto :end
)

rem ---- 4. 写入坐席配置（分机号按电脑名后三位）
set PCNO=%COMPUTERNAME:~-3%
set EXT=6%PCNO%
copy /y "%CLIENT_INI%" "C:\Program Files\SoftPhone\AgentClient.ini" >nul
powershell -NoProfile -Command "(Get-Content 'C:\Program Files\SoftPhone\AgentClient.ini') -replace '6337', '%EXT%' | Set-Content 'C:\Program Files\SoftPhone\AgentClient.ini'"
echo [%date% %time%] 分机 %EXT% 已写入 >> %LOG%

rem ---- 5. 工单系统快捷方式与自动登录
copy /y "%SHARE%\tools\工单自动登录.vbs" "%PUBLIC%\Desktop\工单自动登录.vbs" >nul
reg add "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v KefuAutoLogin /t REG_SZ /d "wscript.exe \"%PUBLIC%\Desktop\工单自动登录.vbs\"" /f >nul

rem ---- 6. 安全设置
reg add "HKLM\SYSTEM\CurrentControlSet\Services\USBSTOR" /v Start /t REG_DWORD /d 4 /f >nul
reg add "HKCU\Software\Policies\Microsoft\Windows\Control Panel\Desktop" /v ScreenSaveTimeOut /t REG_SZ /d 300 /f >nul
reg add "HKCU\Software\Policies\Microsoft\Windows\Control Panel\Desktop" /v ScreenSaverIsSecure /t REG_SZ /d 1 /f >nul
echo [%date% %time%] 已禁用 U 盘并设置锁屏 >> %LOG%

rem ---- 7. 时间同步
w32tm /config /manualpeerlist:"ntp.pengyu-tech.example" /syncfromflags:manual /update >nul
w32tm /resync >nul

rem ---- 8. 安装内部根证书（工单系统与录音平台使用内部 CA）
certutil -addstore -f Root "%SHARE%\tools\pengyu-root-ca.cer" >nul
if errorlevel 1 (
    echo 根证书导入失败，浏览器访问工单系统会提示证书错误
    echo [%date% %time%] 根证书导入失败 >> %LOG%
) else (
    echo [%date% %time%] 根证书已导入 >> %LOG%
)

rem ---- 9. 默认打印机（客服区只有一台）
rundll32 printui.dll,PrintUIEntry /in /n "\\kf-print01.corp.pengyu-tech.example\KF-MFP-01" >nul 2>&1
rundll32 printui.dll,PrintUIEntry /y /n "\\kf-print01.corp.pengyu-tech.example\KF-MFP-01" >nul 2>&1
echo [%date% %time%] 默认打印机已设置 >> %LOG%

rem ---- 10. 打印结果
echo.
echo 初始化完成：
echo   电脑名   %COMPUTERNAME%
echo   分机     %EXT%
echo   共享盘   K: = %SHARE%
echo   日志     %LOG%
echo [%date% %time%] 完成 >> %LOG%

:end
echo.
echo 按任意键退出
pause >nul
endlocal
