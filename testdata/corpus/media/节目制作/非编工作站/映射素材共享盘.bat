@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
rem 非编工作站开机映射素材共享盘（节目制作部 / 新闻中心非编机房）
rem 仲伟 2026-02 修改：增加近线盘和播出备播盘
setlocal enabledelayedexpansion

set FS=\\nle-fs01
set USER=nleadmin
set PASS=Nle@Ys2019
set LOG=C:\NleTools\map_share.log

echo %date% %time% 开始映射 >> %LOG%

rem 先清掉已有映射，避免盘符冲突
net use M: /delete /y >nul 2>&1
net use N: /delete /y >nul 2>&1
net use P: /delete /y >nul 2>&1
net use R: /delete /y >nul 2>&1

rem 等网卡就绪，最多等 60 秒
set /a WAIT=0
:waitnet
ping -n 1 nle-fs01 >nul 2>&1
if errorlevel 1 (
    set /a WAIT+=5
    if !WAIT! GEQ 60 goto neterr
    timeout /t 5 /nobreak >nul
    goto waitnet
)

net use M: %FS%\material /user:%USER% %PASS% /persistent:no
if errorlevel 1 goto maperr
echo %date% %time% M: 素材盘 成功 >> %LOG%

net use N: %FS%\nearline /user:%USER% %PASS% /persistent:no
if errorlevel 1 goto maperr
echo %date% %time% N: 近线盘 成功 >> %LOG%

net use P: %FS%\playready /user:%USER% %PASS% /persistent:no
if errorlevel 1 goto maperr
echo %date% %time% P: 备播盘 成功 >> %LOG%

net use R: %FS%\render /user:%USER% %PASS% /persistent:no
if errorlevel 1 goto maperr
echo %date% %time% R: 渲染输出盘 成功 >> %LOG%

rem 同步非编工程模板
if exist M:\templates\2026 (
    robocopy M:\templates\2026 D:\NleTemplates /MIR /R:1 /W:1 /NP /NFL /NDL >> %LOG%
)

rem 检查剩余空间，低于 500G 给出提示
for /f "tokens=3" %%a in ('dir M:\ ^| find "可用字节"') do set FREE=%%a
echo %date% %time% 素材盘剩余 !FREE! 字节 >> %LOG%

rem 检查渲染盘可写，非编渲染失败多半是这里
echo test > R:\_write_test_%COMPUTERNAME%.tmp 2>nul
if exist R:\_write_test_%COMPUTERNAME%.tmp (
    del R:\_write_test_%COMPUTERNAME%.tmp
    echo %date% %time% R: 可写 >> %LOG%
) else (
    echo %date% %time% R: 不可写 >> %LOG%
    msg * "渲染输出盘不可写，请联系技术中心"
)

rem 清理 7 天前的本地缓存
forfiles /p D:\NleCache /s /m *.* /d -7 /c "cmd /c del /q @path" >nul 2>&1
echo %date% %time% 本地缓存已清理 >> %LOG%

rem 素材盘目录结构检查，缺目录时自动补建
for %%d in (news variety drama doc ad promo) do (
    if not exist M:\%%d (
        mkdir M:\%%d
        echo %date% %time% 补建目录 M:\%%d >> %LOG%
    )
)

rem 记录本机信息，方便技术中心排查
echo %date% %time% 主机 %COMPUTERNAME% 用户 %USERNAME% >> %LOG%
ipconfig | find "IPv4" >> %LOG%

rem 启动非编客户端
if exist "C:\Program Files\MoyuanNLE\nle.exe" (
    start "" "C:\Program Files\MoyuanNLE\nle.exe"
)

echo %date% %time% 映射完成 >> %LOG%
goto end

:neterr
echo %date% %time% 等待网络超时 >> %LOG%
msg * "无法连接非编存储，请联系技术中心 6638002"
goto end

:maperr
echo %date% %time% 映射失败 错误码 %errorlevel% >> %LOG%
msg * "素材盘映射失败，请联系技术中心"
goto end

:end
endlocal
exit /b 0
