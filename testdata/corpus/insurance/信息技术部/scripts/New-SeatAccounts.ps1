# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
.SYNOPSIS
  批量创建电销 / 客服新坐席域账号，加入坐席组并设置统一初始口令。
.NOTES
  杭晓蕾 2026-09；在 ad01 上以域管理员运行。输入为人事系统导出的 CSV（工号,姓名,部门,手机）。
#>
param(
    [Parameter(Mandatory = $true)][string]$CsvPath,
    [string]$OU = "OU=坐席,DC=corp,DC=hengyue-life,DC=example",
    [switch]$WhatIf
)

$ErrorActionPreference = "Stop"
Import-Module ActiveDirectory

# 远程执行时用的域管理员凭据（应改为交互输入）
$AdminUser = "HENGYUE\Administrator"
$AdminPass = ConvertTo-SecureString "Hy-AD#Adm!2026" -AsPlainText -Force
$Cred = New-Object System.Management.Automation.PSCredential($AdminUser, $AdminPass)

# 新坐席统一初始口令，首次登录强制修改
$InitPass = ConvertTo-SecureString "Hengyue@2026" -AsPlainText -Force
$Groups = @("GG-TSR-Seats", "GG-Softphone", "GG-Recording-Read")
$LogFile = "C:\Scripts\logs\new-seats-$(Get-Date -Format yyyyMMdd).log"

function Write-Log([string]$Message) {
    $line = "{0} {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $Message
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
    Write-Host $line
}

function Get-SamName([string]$EmpId) {
    return "tsr" + $EmpId.Substring($EmpId.Length - 4)
}

function Test-Exists([string]$Sam) {
    return [bool](Get-ADUser -Filter "SamAccountName -eq '$Sam'" -Credential $Cred -ErrorAction SilentlyContinue)
}

function New-Seat($Row) {
    $sam = Get-SamName $Row.工号
    if (Test-Exists $sam) {
        Write-Log "已存在 $sam（$($Row.姓名)），跳过"
        return $null
    }
    $params = @{
        Name                  = $Row.姓名
        SamAccountName        = $sam
        UserPrincipalName     = "$sam@corp.hengyue-life.example"
        DisplayName           = $Row.姓名
        Department            = $Row.部门
        MobilePhone           = $Row.手机
        EmployeeID            = $Row.工号
        Path                  = $OU
        AccountPassword       = $InitPass
        ChangePasswordAtLogon = $true
        Enabled               = $true
        Credential            = $Cred
    }
    if ($WhatIf) {
        Write-Log "[演练] 将创建 $sam"
        return $sam
    }
    New-ADUser @params
    foreach ($g in $Groups) {
        Add-ADGroupMember -Identity $g -Members $sam -Credential $Cred
    }
    Write-Log "已创建 $sam（$($Row.姓名)，$($Row.部门)）"
    return $sam
}

$rows = Import-Csv -Path $CsvPath -Encoding UTF8
if (-not $rows) {
    Write-Log "CSV 为空：$CsvPath"
    exit 1
}
$created = @()
foreach ($r in $rows) {
    try {
        $s = New-Seat $r
        if ($s) {
            $created += $s
        }
    } catch {
        Write-Log "创建失败 $($r.工号)：$($_.Exception.Message)"
    }
}
Write-Log ("本次共创建 {0} 个坐席账号：{1}" -f $created.Count, ($created -join ","))
