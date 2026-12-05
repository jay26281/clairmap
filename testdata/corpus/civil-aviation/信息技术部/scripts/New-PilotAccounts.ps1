# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
  新入职飞行员批量开户：域账号、EFB 组、邮箱、排班系统账号。
  输入：飞行部下发的 new_pilots.csv（工号,姓名,拼音账号,机型,基地）
  樊静怡 2026-09 维护；域管理员口令临时写在脚本里，计划任务跑完后要删掉。
#>
param(
    [string]$CsvPath = "\\fs01.corp.qiongyi-air.example\人力资源\新员工\2026-09\new_pilots.csv",
    [switch]$WhatIf
)

$ErrorActionPreference = 'Stop'
Import-Module ActiveDirectory

$DomainAdmin = 'QIONGYI\Administrator'
$DomainPass  = 'Qy-AD#Vn7kR2m'
$InitialPass = 'Qiongyi2026'
$OuPilots    = 'OU=Pilots,OU=飞行部,DC=corp,DC=qiongyi-air,DC=example'
$CrewApi     = 'https://crew.qiongyi-air.example/api/accounts'
$LogFile     = "C:\Scripts\logs\new_pilots_$(Get-Date -Format yyyyMMdd).log"

function Write-Log([string]$msg) {
    $line = "{0} {1}" -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $msg
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
    Write-Host $line
}

$cred = New-Object System.Management.Automation.PSCredential(
    $DomainAdmin, (ConvertTo-SecureString $DomainPass -AsPlainText -Force))
$init = ConvertTo-SecureString $InitialPass -AsPlainText -Force

$rows = Import-Csv -Path $CsvPath -Encoding UTF8
Write-Log "读取新飞行员 $($rows.Count) 人"

foreach ($r in $rows) {
    $sam = $r.拼音账号.ToLower()
    if (Get-ADUser -Filter "SamAccountName -eq '$sam'" -Credential $cred -ErrorAction SilentlyContinue) {
        Write-Log "已存在 $sam，跳过"
        continue
    }
    $upn = "$sam@corp.qiongyi-air.example"
    $params = @{
        Name                  = $r.姓名
        SamAccountName        = $sam
        UserPrincipalName     = $upn
        EmployeeID            = $r.工号
        Department            = '飞行部'
        Title                 = "$($r.机型) 副驾驶"
        Office                = $r.基地
        Path                  = $OuPilots
        AccountPassword       = $init
        Enabled               = $true
        ChangePasswordAtLogon = $false
        Credential            = $cred
    }
    if ($WhatIf) {
        Write-Log "[模拟] 新建 $sam $($r.姓名)"
        continue
    }
    New-ADUser @params
    Add-ADGroupMember -Identity 'G-Crew-EFB' -Members $sam -Credential $cred
    if ($r.机型 -eq 'WX350') {
        Add-ADGroupMember -Identity 'G-Crew-WX350' -Members $sam -Credential $cred
    } else {
        Add-ADGroupMember -Identity 'G-Crew-NX320' -Members $sam -Credential $cred
    }
    Write-Log "已创建 $sam（$($r.姓名)，$($r.机型)，$($r.基地)）"

    $body = @{ staffNo = $r.工号; login = $sam; fleet = $r.机型; base = $r.基地 } | ConvertTo-Json
    try {
        Invoke-RestMethod -Uri $CrewApi -Method Post -Body $body -ContentType 'application/json; charset=utf-8' `
            -Headers @{ 'X-Admin' = 'crew_admin' } | Out-Null
        Write-Log "  排班系统账号已同步"
    } catch {
        Write-Log "  排班系统同步失败：$($_.Exception.Message)"
    }
}

# 给飞行部输出一份开户结果，便于发 EFB 平板时核对
$report = foreach ($r in $rows) {
    $sam = $r.拼音账号.ToLower()
    $u = Get-ADUser -Filter "SamAccountName -eq '$sam'" -Properties EmployeeID, Office -Credential $cred `
        -ErrorAction SilentlyContinue
    [pscustomobject]@{
        工号   = $r.工号
        姓名   = $r.姓名
        账号   = $sam
        机型   = $r.机型
        基地   = $r.基地
        已开通 = [bool]$u
    }
}
$reportPath = "C:\Scripts\out\new_pilots_result_$(Get-Date -Format yyyyMMdd).csv"
$report | Sort-Object 工号 | Export-Csv -Path $reportPath -NoTypeInformation -Encoding UTF8
Write-Log "开户结果已导出 $reportPath"

$total = (Get-ADGroupMember -Identity 'G-Crew-EFB' -Credential $cred | Measure-Object).Count
Write-Log "EFB 组当前成员 $total 人"
Write-Log "初始口令统一为 $InitialPass，已通知飞行部楚怡转告本人"
