@echo off
REM 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
chcp 936 >nul
rem ================================================================
rem 映射文件服务器共享盘
rem 信息中心下发给各处室办公电脑，开机后由组策略登录脚本调用
rem 2026-08-18 更新：增加政务服务处盘符，旧的 Y 盘改为只读
rem 主共享位于 \\fs01.linlan-data.example\公共资料（Z 盘），各部门盘在 \\fs01.linlan-data.example\部门 下
rem ================================================================
setlocal enabledelayedexpansion

set SERVER=fs01.linlan-data.example
set SVC_USER=LINLAN\svc_mapdrive
set SVC_PASS=Svc#Map2026k

echo 正在检查网络连接...
ping -n 1 -w 1500 %SERVER% >nul
if errorlevel 1 (
    echo 无法连接文件服务器 %SERVER%，请检查网线或联系信息中心。
    exit /b 1
)

rem 先断开旧的映射，避免重复连接报错 1219
for %%d in (P Q R S Y Z) do (
    net use %%d: /delete /y >nul 2>&1
)

echo 映射公共资料盘 Z:
net use Z: \\%SERVER%\公共资料 /user:%SVC_USER% %SVC_PASS% /persistent:no
if errorlevel 1 goto :fail

echo 映射表格模板盘 Y:（只读）
net use Y: \\%SERVER%\表格模板 /user:%SVC_USER% %SVC_PASS% /persistent:no
if errorlevel 1 goto :fail

rem 按计算机名前缀映射部门盘
set PC=%COMPUTERNAME%
set DEPT=
echo %PC% | findstr /b /i "BGS" >nul && set DEPT=办公室
echo %PC% | findstr /b /i "ZWFW" >nul && set DEPT=政务服务处
echo %PC% | findstr /b /i "SJZY" >nul && set DEPT=数据资源处
echo %PC% | findstr /b /i "DZZW" >nul && set DEPT=电子政务处
echo %PC% | findstr /b /i "WLAQ" >nul && set DEPT=网络安全科
echo %PC% | findstr /b /i "JCZX" >nul && set DEPT=信息中心

if "%DEPT%"=="" (
    echo 未识别的计算机名前缀 %PC%，仅映射公共盘。
    goto :done
)

echo 映射部门盘 P:（%DEPT%）
net use P: \\%SERVER%\部门\%DEPT% /user:%SVC_USER% %SVC_PASS% /persistent:no
if errorlevel 1 (
    echo 部门盘映射失败，可能尚未开通权限，请联系信息中心。
)

if /i "%DEPT%"=="网络安全科" (
    echo 映射安全审计盘 S:
    net use S: \\%SERVER%\安全审计 /user:%SVC_USER% %SVC_PASS% /persistent:no
)

rem 政务服务处与办公室的电脑额外添加共享打印机
if /i "%DEPT%"=="政务服务处" (
    echo 添加窗口回执打印机...
    rundll32 printui.dll,PrintUIEntry /in /n "\\%SERVER%\ZW-HP-04" /q
    rundll32 printui.dll,PrintUIEntry /y /n "\\%SERVER%\ZW-HP-04" /q
)
if /i "%DEPT%"=="办公室" (
    echo 添加文印室打印机...
    rundll32 printui.dll,PrintUIEntry /in /n "\\%SERVER%\BGS-RICOH-02" /q
)

:done
rem 记录本次映射结果，便于信息中心排查，日志保留在用户临时目录
set LOGDIR=%TEMP%\mapdrive
if not exist "%LOGDIR%" mkdir "%LOGDIR%"
echo %date% %time% %COMPUTERNAME% %USERNAME% dept=%DEPT% done >> "%LOGDIR%\mapdrive.log"
echo.
echo 映射完成：
net use
echo 如有问题请拨打信息中心服务台 内线 8008。
endlocal
exit /b 0

:fail
echo 映射失败，错误码 %errorlevel%。请确认电脑已加入 linlan-data.example 域。
endlocal
exit /b 2
