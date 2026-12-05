@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
rem ==============================================================
rem  放射科阅片工作站登录脚本：映射 PACS 影像共享并检查阅片软件
rem  放射科 刘洋 2022-09 整理，通过组策略登录脚本分发到阅片工作站
rem ==============================================================
setlocal enabledelayedexpansion
chcp 936 >nul

set PACS_SHARE=\\pacs.linlan-hospital.example\dicom$
set PACS_USER=pacs_reader
set PACS_PASS=Pacs#Read2024
set VIEWER_DIR=C:\Program Files\LlchViewer
set LOG=%TEMP%\map_pacs_share.log

echo [%date% %time%] 开始映射 PACS 影像共享 >> %LOG%

rem --- 先清理旧映射，避免错误 1219（同一服务器使用多个凭据）
net use P: /delete /y >nul 2>&1
net use \\pacs.linlan-hospital.example /delete /y >nul 2>&1

echo 正在连接影像服务器，请稍候……
net use P: %PACS_SHARE% %PACS_PASS% /user:LLCH\%PACS_USER% /persistent:no >> %LOG% 2>&1
if errorlevel 1 (
    echo 映射失败，请联系信息科 8021，并把 %LOG% 发给值班人员。
    echo [%date% %time%] 映射失败 errorlevel=%errorlevel% >> %LOG%
    goto :checkviewer
)
echo 影像共享已映射为 P: 盘。

:checkviewer
if not exist "%VIEWER_DIR%\viewer.exe" (
    echo 未找到阅片软件，请联系信息科重新安装。
    echo [%date% %time%] 缺少 viewer.exe >> %LOG%
    goto :checkcache
)
for /f "tokens=2 delims==" %%v in ('wmic datafile where "name='C:\\Program Files\\LlchViewer\\viewer.exe'" get Version /value ^| find "="') do set VIEWER_VER=%%v
echo 阅片软件版本：%VIEWER_VER%

:checkcache
rem --- 本地影像缓存超过 20GB 时提醒清理
set CACHE=D:\dicom_cache
if exist %CACHE% (
    set SIZE=0
    for /f "tokens=3" %%s in ('dir /s /-c %CACHE% ^| find "个文件"') do set SIZE=%%s
    echo 本地影像缓存：!SIZE! 字节
)

rem --- 阅片参数：窗宽窗位预设、默认布局
copy /y P:\config\viewer-presets.ini "%VIEWER_DIR%\presets.ini" >nul 2>&1
if exist "%VIEWER_DIR%\presets.ini" (
    echo 已同步窗宽窗位预设。
) else (
    echo 未能同步窗宽窗位预设，将使用本机默认值。
)

rem --- 诊断显示器分辨率检查：放射科诊断用 5MP 显示器要求 2560x2048
set RES_OK=0
for /f "tokens=2 delims==" %%w in ('wmic path Win32_VideoController get CurrentHorizontalResolution /value ^| find "="') do (
    if %%w GEQ 2560 set RES_OK=1
)
if "%RES_OK%"=="0" (
    echo 提示：当前显示器分辨率低于 2560 像素，仅可用于浏览，不得出具诊断报告。
    echo [%date% %time%] 分辨率不足，%COMPUTERNAME% >> %LOG%
)

rem --- 时间同步：阅片工作站时间与 PACS 服务器偏差超过 2 分钟会导致检查时间错位
net time \\pacs.linlan-hospital.example /set /y >nul 2>&1
if errorlevel 1 echo [%date% %time%] 时间同步失败 >> %LOG%

rem --- 打印机映射：诊断室共用一台胶片打印机，登录后自动连接（失败不影响阅片）
set FILM_PRINTER=\\pacs.linlan-hospital.example\FilmPrinter01
net use LPT2: %FILM_PRINTER% /persistent:no >nul 2>&1
if errorlevel 1 (
    echo [%date% %time%] 胶片打印机连接失败，可稍后手工添加 >> %LOG%
) else (
    echo 已连接胶片打印机 FilmPrinter01。
)

rem --- 阅片软件自动更新：服务器上的版本号文件比本机新时才复制安装包
if exist P:\software\viewer-version.txt (
    set /p SRV_VER=<P:\software\viewer-version.txt
    if not "!SRV_VER!"=="!VIEWER_VER!" (
        echo 服务器上有新版本 !SRV_VER!，请在下班后联系信息科升级。
        echo [%date% %time%] 发现新版本 !SRV_VER!，本机 !VIEWER_VER! >> %LOG%
    )
)

rem --- 登录日志
echo %date% %time% %COMPUTERNAME% %USERNAME% >> P:\logs\reader-login.log 2>nul

rem --- 日志超过 200KB 时轮转，只保留最近一份
for %%f in (%LOG%) do if %%~zf GTR 204800 move /y %LOG% %LOG%.old >nul

echo 完成。
endlocal
exit /b 0
