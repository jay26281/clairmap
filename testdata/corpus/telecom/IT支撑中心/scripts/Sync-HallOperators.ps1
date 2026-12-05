# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
.SYNOPSIS
  按 CRM 营业员工号导出批量创建 / 停用域账号（营业厅 OU）
.DESCRIPTION
  韩旭 2026-09。输入为客户服务中心每月导出的营业员清单（UTF-16 制表符分隔）。
  新账号统一初始口令，首次登录强制修改；暂停状态的工号同步停用域账号。
#>
param(
    [Parameter(Mandatory = $true)][string]$InputFile,
    [string]$OU = "OU=营业厅,DC=corp,DC=jiuyu-telecom,DC=example",
    [switch]$WhatIf
)

Import-Module ActiveDirectory

$InitialPassword = "Jiuyu@2026"
$Domain = "corp.jiuyu-telecom.example"
$LogFile = "C:\Scripts\logs\hall_accounts_$(Get-Date -Format yyyyMMdd).log"
$SecurePw = ConvertTo-SecureString $InitialPassword -AsPlainText -Force

function Write-Log([string]$Message) {
    $line = "{0} {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $Message
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
    Write-Host $line
}

function Get-Operators([string]$Path) {
    $lines = Get-Content -Path $Path -Encoding Unicode | Select-Object -Skip 1
    foreach ($l in $lines) {
        $f = $l -split "`t"
        if ($f.Count -lt 7) { continue }
        [pscustomobject]@{
            Id     = $f[0].ToLower()
            Name   = $f[1]
            Hall   = $f[2]
            Mobile = $f[3]
            Role   = $f[5]
            State  = $f[6]
        }
    }
}

function Ensure-Account($op) {
    $u = Get-ADUser -Filter "SamAccountName -eq '$($op.Id)'" -ErrorAction SilentlyContinue
    if ($null -eq $u) {
        if ($op.State -ne "正常") { return }
        $params = @{
            Name                  = "$($op.Name)($($op.Id))"
            SamAccountName        = $op.Id
            UserPrincipalName     = "$($op.Id)@$Domain"
            DisplayName           = $op.Name
            Department            = $op.Hall
            MobilePhone           = $op.Mobile
            Path                  = $OU
            AccountPassword       = $SecurePw
            ChangePasswordAtLogon = $true
            Enabled               = $true
        }
        if ($WhatIf) { Write-Log "将创建 $($op.Id) $($op.Name)"; return }
        New-ADUser @params
        Add-ADGroupMember -Identity "GRP-HALL-CRM" -Members $op.Id
        if ($op.Role -eq "厅主管") { Add-ADGroupMember -Identity "GRP-HALL-SUPERVISOR" -Members $op.Id }
        Write-Log "已创建 $($op.Id) $($op.Name)"
    }
    elseif ($op.State -ne "正常" -and $u.Enabled) {
        if ($WhatIf) { Write-Log "将停用 $($op.Id)"; return }
        Disable-ADAccount -Identity $op.Id
        Write-Log "已停用 $($op.Id)（工号状态 $($op.State)）"
    }
}

$ops = @(Get-Operators -Path $InputFile)
Write-Log "读取营业员 $($ops.Count) 人"
$created = 0
foreach ($op in $ops) {
    try {
        Ensure-Account $op
        $created++
    }
    catch {
        Write-Log "处理 $($op.Id) 失败：$($_.Exception.Message)"
    }
}
$disabled = @(Get-ADUser -Filter 'Enabled -eq $false' -SearchBase $OU).Count
Write-Log "营业厅 OU 已停用账号 $disabled 个"
if ($disabled -gt 100) {
    Write-Log "停用账号超过 100 个，建议按季度清理"
}
$stale = @(Search-ADAccount -AccountInactive -TimeSpan 90.00:00:00 -UsersOnly -SearchBase $OU).Count
Write-Log "90 天未登录账号 $stale 个"
$total = (Get-ADUser -Filter * -SearchBase $OU).Count
Write-Log "处理完成 $created 人，营业厅 OU 现有账号 $total 个"
