# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
  New-StaffAccounts.ps1 —— 按人事提供的 CSV 批量创建新员工域账号
  用法：.\New-StaffAccounts.ps1 -Csv .\newstaff-2026-03.csv
  邹梓涵 2026-03
#>
param(
    [Parameter(Mandatory = $true)][string]$Csv,
    [string]$OU = "OU=Staff,OU=Chengjiang,DC=corp,DC=kunyu-energy,DC=example",
    [switch]$WhatIf
)

$ErrorActionPreference = "Stop"
Import-Module ActiveDirectory

# 非域控机器上运行时使用的管理员凭据（应改为 Get-Credential）
$adminUser = "KUNYU\Administrator"
$adminPass = ConvertTo-SecureString "Ky-AD#Adm!2026" -AsPlainText -Force
$cred = New-Object System.Management.Automation.PSCredential($adminUser, $adminPass)

$initialPassword = ConvertTo-SecureString "Kunyu@2026" -AsPlainText -Force
$server = "ad01.corp.kunyu-energy.example"

function Get-Pinyin([string]$account) {
    return $account.ToLower().Trim()
}

function Test-AccountExists([string]$sam) {
    try {
        Get-ADUser -Identity $sam -Server $server -Credential $cred | Out-Null
        return $true
    } catch {
        return $false
    }
}

$rows = Import-Csv -Path $Csv -Encoding UTF8
$created = @()
$skipped = @()

foreach ($r in $rows) {
    $sam = Get-Pinyin $r.Account
    if (Test-AccountExists $sam) {
        $skipped += $sam
        continue
    }
    $params = @{
        Name                  = $r.Name
        SamAccountName        = $sam
        UserPrincipalName     = "$sam@corp.kunyu-energy.example"
        DisplayName           = $r.Name
        Department            = $r.Department
        Title                 = $r.Title
        MobilePhone           = $r.Mobile
        EmailAddress          = "$sam@kunyu-energy.example"
        Path                  = $OU
        AccountPassword       = $initialPassword
        Enabled               = $true
        ChangePasswordAtLogon = $false
        Server                = $server
        Credential            = $cred
    }
    if ($WhatIf) {
        Write-Host "[WhatIf] 创建 $sam ($($r.Name))"
        continue
    }
    New-ADUser @params
    if ($r.Department -eq "信息中心") {
        Add-ADGroupMember -Identity "IT-Ops" -Members $sam -Server $server -Credential $cred
    }
    $created += $sam
}

Write-Host ("新建 {0} 个账号，跳过 {1} 个" -f $created.Count, $skipped.Count)
if ($skipped.Count -gt 0) {
    Write-Host ("已存在：" + ($skipped -join ", "))
}

$report = Join-Path $PSScriptRoot ("created-{0:yyyyMMdd}.txt" -f (Get-Date))
$created | Set-Content -Path $report -Encoding UTF8
Write-Host "清单已写入 $report"

foreach ($sam in $created) {
    $u = Get-ADUser -Identity $sam -Server $server -Credential $cred -Properties whenCreated
    Write-Host ("{0,-12} {1}" -f $u.SamAccountName, $u.whenCreated)
}

$summary = [pscustomobject]@{
    Created = $created.Count
    Skipped = $skipped.Count
    Csv     = (Resolve-Path $Csv).Path
}
$summary | Format-List
if ($created.Count -gt 10) {
    Write-Warning "一次创建超过 10 个账号，请通知安全环保部备案"
}
