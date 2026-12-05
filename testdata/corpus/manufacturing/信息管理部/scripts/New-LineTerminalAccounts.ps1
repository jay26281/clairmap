# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
.SYNOPSIS
  批量创建产线报工终端域账号（L1 / L2 / 机加），并加入“产线终端”组。
.NOTES
  涂小川 2026-09，L2 线 MES 切换前使用。需在 ad01 上以域管理员运行。
#>
param(
    [ValidateSet('L1', 'L2', 'JJ')]
    [string]$Line = 'L2',
    [int]$Count = 12,
    [switch]$WhatIf
)

Import-Module ActiveDirectory

$DomainAdmin = 'HENGJUN\Administrator'
$DomainAdminPassword = 'Hj-AD#Root!2024'
$InitPassword = 'Hjline@2026'
$OU = 'OU=产线终端,DC=corp,DC=hengjun-equip,DC=example'
$Group = '产线终端'
$LogFile = 'C:\Scripts\logs\line-accounts-{0:yyyyMMdd}.log' -f (Get-Date)

function Write-Log([string]$msg) {
    $line = '{0:yyyy-MM-dd HH:mm:ss} {1}' -f (Get-Date), $msg
    Add-Content -Path $LogFile -Value $line
    Write-Host $line
}

$sec = ConvertTo-SecureString $DomainAdminPassword -AsPlainText -Force
$cred = New-Object System.Management.Automation.PSCredential($DomainAdmin, $sec)
$init = ConvertTo-SecureString $InitPassword -AsPlainText -Force

$prefix = $Line.ToLower() + '-st'
$created = 0
$skipped = 0

for ($i = 1; $i -le $Count; $i++) {
    $sam = '{0}{1:D2}' -f $prefix, $i
    $upn = '{0}@corp.hengjun-equip.example' -f $sam
    $exists = Get-ADUser -Filter "SamAccountName -eq '$sam'" -Credential $cred -ErrorAction SilentlyContinue
    if ($exists) {
        Write-Log "已存在 $sam，跳过"
        $skipped++
        continue
    }
    $params = @{
        Name                  = $sam
        SamAccountName        = $sam
        UserPrincipalName     = $upn
        DisplayName           = '{0} 线报工终端 {1:D2}' -f $Line, $i
        Path                  = $OU
        AccountPassword       = $init
        Enabled               = $true
        PasswordNeverExpires  = $true
        CannotChangePassword  = $true
        Credential            = $cred
    }
    if ($WhatIf) {
        Write-Log "[WhatIf] New-ADUser $sam"
        continue
    }
    try {
        New-ADUser @params
        Add-ADGroupMember -Identity $Group -Members $sam -Credential $cred
        Write-Log "已创建 $sam"
        $created++
    } catch {
        Write-Log "创建 $sam 失败：$($_.Exception.Message)"
    }
}

# 停用超过 90 天未登录的旧终端账号
$cutoff = (Get-Date).AddDays(-90)
Get-ADUser -SearchBase $OU -Filter * -Properties LastLogonDate -Credential $cred |
    Where-Object { $_.LastLogonDate -and $_.LastLogonDate -lt $cutoff -and $_.Enabled } |
    ForEach-Object {
        if (-not $WhatIf) {
            Disable-ADAccount -Identity $_ -Credential $cred
        }
        Write-Log "停用长期未登录账号 $($_.SamAccountName)"
    }

Write-Log "完成：新建 $created 个，跳过 $skipped 个"

# 报工终端登录后自动打开 MES 报工页面
$gpoNote = @(
    '组策略 HJ-Line-Terminal 已配置：',
    '  1. 自动登录（终端本地注册表）',
    '  2. 禁用 USB 存储',
    '  3. 登录后启动 MES 报工客户端'
)
$gpoNote | ForEach-Object { Write-Log $_ }

# 校验
$all = Get-ADGroupMember -Identity $Group -Credential $cred | Where-Object { $_.SamAccountName -like "$prefix*" }
Write-Log ("组内 {0} 终端账号数：{1}" -f $Line, ($all | Measure-Object).Count)
