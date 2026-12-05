# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
  New-StaffAccounts.ps1 —— 按人事处提供的 CSV 批量创建新入职教职工的 AD 域账号
  林雨桐 2026-09；每学期开学前执行一次
  CSV 列：工号,姓名,拼音,部门,手机
#>
param(
    [Parameter(Mandatory = $true)][string]$CsvPath,
    [switch]$WhatIfMode
)

$ErrorActionPreference = "Stop"
Import-Module ActiveDirectory

$DomainController = "dc01.ad.linlan-ut.example"
$AdminUser = "LUT\Administrator"
$AdminPass = ConvertTo-SecureString "Lut-AD#Adm2021" -AsPlainText -Force
$Cred = New-Object System.Management.Automation.PSCredential($AdminUser, $AdminPass)

# 统一初始口令，首次登录强制修改
$InitialPassword = ConvertTo-SecureString "Lut@123456" -AsPlainText -Force

$OuMap = @{
    "信息化办公室（网络中心）" = "OU=XXB,OU=Staff,DC=ad,DC=linlan-ut,DC=example"
    "教务处"                 = "OU=JWC,OU=Staff,DC=ad,DC=linlan-ut,DC=example"
    "学生工作处"             = "OU=XGC,OU=Staff,DC=ad,DC=linlan-ut,DC=example"
    "计算机学院"             = "OU=JSJ,OU=Faculty,DC=ad,DC=linlan-ut,DC=example"
}
$DefaultOu = "OU=NewStaff,DC=ad,DC=linlan-ut,DC=example"

function Write-Log([string]$msg) {
    $line = "{0} {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $msg
    Add-Content -Path "C:\Scripts\logs\new-staff.log" -Value $line -Encoding UTF8
    Write-Host $line
}

function Get-SamName([string]$pinyin, [string]$empId) {
    $sam = $pinyin.ToLower() -replace "[^a-z\.]", ""
    if (Get-ADUser -Filter "SamAccountName -eq '$sam'" -Server $DomainController -Credential $Cred) {
        $sam = $sam + $empId.Substring($empId.Length - 2)
    }
    return $sam
}

$rows = Import-Csv -Path $CsvPath -Encoding UTF8
Write-Log ("读取 {0} 条新入职记录" -f $rows.Count)
$created = 0
foreach ($r in $rows) {
    $sam = Get-SamName $r.拼音 $r.工号
    $ou = $OuMap[$r.部门]
    if (-not $ou) { $ou = $DefaultOu }
    $params = @{
        Name                  = $r.姓名
        DisplayName           = $r.姓名
        SamAccountName        = $sam
        UserPrincipalName     = "$sam@ad.linlan-ut.example"
        EmployeeID            = $r.工号
        Department            = $r.部门
        MobilePhone           = $r.手机
        Path                  = $ou
        AccountPassword       = $InitialPassword
        Enabled               = $true
        ChangePasswordAtLogon = $true
        Server                = $DomainController
        Credential            = $Cred
    }
    if ($WhatIfMode) {
        Write-Log "WHATIF 创建 $sam 于 $ou"
        continue
    }
    try {
        New-ADUser @params
        Add-ADGroupMember -Identity "LUT-Staff" -Members $sam -Server $DomainController -Credential $Cred
        if ($r.部门 -like "信息化办公室*") {
            Add-ADGroupMember -Identity "LUT-NIC-Ops" -Members $sam -Server $DomainController -Credential $Cred
        }
        $created++
        Write-Log "已创建 $sam（$($r.姓名)，$($r.部门)）"
    } catch {
        Write-Log "创建 $sam 失败：$($_.Exception.Message)"
    }
}
Write-Log ("完成，共创建 {0} 个账号" -f $created)

# 生成交给人事处的开户回执（不含口令）
$receipt = $rows | ForEach-Object {
    [pscustomobject]@{ 工号 = $_.工号; 姓名 = $_.姓名; 部门 = $_.部门; 状态 = "已开户" }
}
$receipt | Export-Csv -Path ("C:\Scripts\out\receipt-{0}.csv" -f (Get-Date -Format "yyyyMMdd")) -NoTypeInformation -Encoding UTF8
Write-Log "回执已生成"
