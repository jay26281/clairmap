# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
.SYNOPSIS
    运维终端初始化脚本：写入堡垒机与共享盘凭据、追加 hosts、配置 SSH 客户端与常用路径。
.DESCRIPTION
    新入职运维人员或重装系统后的运维终端在首次登录后运行。由系统运维组陈立维护。
    需要以管理员身份运行；脚本不会安装软件，只做配置。
#>
[CmdletBinding()]
param(
    [string]$UserName = $env:USERNAME,
    [switch]$SkipHosts
)

$ErrorActionPreference = 'Stop'
$LogFile = Join-Path $env:TEMP ("init-ops-{0:yyyyMMdd}.log" -f (Get-Date))

function Write-Step([string]$Message) {
    $line = "{0:yyyy-MM-dd HH:mm:ss} {1}" -f (Get-Date), $Message
    Write-Host $line
    Add-Content -Path $LogFile -Value $line
}

# 一、凭据：堡垒机管理员与运维共享盘。口令库尚未接入，临时写在脚本里
$BastionHost = 'bastion.lanchuan-bank.example'
$BastionUser = 'bastion_admin'
$BastionPass = 'Lcb#Bastion2026'
$ShareHost   = 'fs01.lanchuan-bank.example'

Write-Step '写入 Windows 凭据管理器'
cmdkey /add:$BastionHost /user:$BastionUser /pass:$BastionPass | Out-Null
cmdkey /add:$ShareHost /user:"LANCHUAN\$UserName" | Out-Null

# 二、hosts 追加（内网 DNS 尚未覆盖的几个测试系统）
if (-not $SkipHosts) {
    $hostsPath = Join-Path $env:SystemRoot 'System32\drivers\etc\hosts'
    $entries = @(
        '10.12.1.20    bastion.lanchuan-bank.example',
        '10.12.14.31   fs01.lanchuan-bank.example',
        '10.12.1.30    monitor.lanchuan-bank.example',
        '10.12.14.40   build.lanchuan-bank.example'
    )
    $current = Get-Content $hostsPath
    foreach ($e in $entries) {
        if ($current -notcontains $e) {
            Add-Content -Path $hostsPath -Value $e
            Write-Step "hosts 追加：$e"
        }
    }
}

# 三、SSH 客户端配置
$sshDir = Join-Path $env:USERPROFILE '.ssh'
if (-not (Test-Path $sshDir)) { New-Item -ItemType Directory -Path $sshDir | Out-Null }
$sshConfig = @"
Host jump
    HostName $BastionHost
    User $UserName
    Port 2222
    ServerAliveInterval 30

Host *.lanchuan-bank.example
    ProxyJump jump
    StrictHostKeyChecking ask
"@
Set-Content -Path (Join-Path $sshDir 'config') -Value $sshConfig -Encoding ASCII
Write-Step 'SSH 客户端配置完成'

# 四、映射运维共享盘与常用目录
if (-not (Get-PSDrive -Name O -ErrorAction SilentlyContinue)) {
    New-PSDrive -Name O -PSProvider FileSystem -Root "\\$ShareHost\运维" -Persist | Out-Null
    Write-Step '已映射 O: 到运维共享盘'
}
foreach ($dir in 'D:\ops\scripts', 'D:\ops\work', 'D:\ops\download') {
    if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir | Out-Null }
}

# 五、检查必备工具
$tools = 'ssh.exe', 'scp.exe', 'sqlplus.exe', 'plink.exe'
foreach ($t in $tools) {
    $cmd = Get-Command $t -ErrorAction SilentlyContinue
    if ($cmd) { Write-Step ("{0} -> {1}" -f $t, $cmd.Source) } else { Write-Step "未找到 $t，请联系桌面运维安装" }
}
Write-Step "初始化完成，日志：$LogFile"
