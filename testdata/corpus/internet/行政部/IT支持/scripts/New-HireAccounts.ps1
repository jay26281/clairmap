# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
.SYNOPSIS
  新员工账号批量开通：AD（办公域 PENGYU）+ LDAP（SSO）+ 企业邮箱。
.DESCRIPTION
  行政部 IT 桌面支持桂晨曦每批入职前一天运行。输入为人事导出的 CSV（工号,姓名,拼音账号,部门,手机）。
  初始口令统一，首次登录强制修改（LDAP 侧 pwdReset 在 SSO 迁移后失效，见安全部工单 SEC-2026-0912）。
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$CsvPath,
    [string]$OU = "OU=Staff,DC=corp,DC=pengyu-tech,DC=example",
    [switch]$WhatIf
)

$ErrorActionPreference = "Stop"
Import-Module ActiveDirectory

$InitialPassword = "Pengyu@2026"
$LdapServer = "sso.pengyu-tech.example"
$LdapBindDn = "cn=admin,dc=pengyu-tech,dc=example"
$LdapBindPw = "Ldap#Root-2023"
$MailApi = "https://mail.pengyu-tech.example/api/v1/users"
$MailApiKey = "pymail-ak-5c2e8f0a17"
$LogFile = "\\nas01.corp.pengyu-tech.example\it\onboarding\logs\new-hire-$(Get-Date -Format yyyyMMdd).log"

function Write-Log([string]$msg) {
    $line = "{0} {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $msg
    Write-Host $line
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
}

function New-AdAccount($row) {
    $sam = $row.拼音账号
    if (Get-ADUser -Filter "SamAccountName -eq '$sam'" -ErrorAction SilentlyContinue) {
        Write-Log "AD 已存在 $sam，跳过"
        return
    }
    $secure = ConvertTo-SecureString $InitialPassword -AsPlainText -Force
    New-ADUser -Name $row.姓名 -SamAccountName $sam -UserPrincipalName "$sam@corp.pengyu-tech.example" `
        -EmployeeID $row.工号 -Department $row.部门 -MobilePhone $row.手机 -Path $OU `
        -AccountPassword $secure -Enabled $true -ChangePasswordAtLogon $true -WhatIf:$WhatIf
    Write-Log "AD 已创建 $sam（$($row.部门)）"
}

function New-LdapAccount($row) {
    $sam = $row.拼音账号
    $ldif = @"
dn: uid=$sam,ou=people,dc=pengyu-tech,dc=example
objectClass: inetOrgPerson
uid: $sam
cn: $($row.姓名)
sn: $($row.姓名.Substring(0,1))
mail: $sam@pengyu-tech.example
mobile: $($row.手机)
employeeNumber: $($row.工号)
userPassword: $InitialPassword
"@
    $tmp = New-TemporaryFile
    Set-Content -Path $tmp -Value $ldif -Encoding UTF8
    if (-not $WhatIf) {
        & ldapadd.exe -H "ldaps://$LdapServer" -D $LdapBindDn -w $LdapBindPw -f $tmp | Out-Null
    }
    Remove-Item $tmp
    Write-Log "LDAP 已创建 $sam"
}

function New-Mailbox($row) {
    $body = @{ account = $row.拼音账号; name = $row.姓名; dept = $row.部门; quotaMB = 10240 } | ConvertTo-Json
    if (-not $WhatIf) {
        Invoke-RestMethod -Method Post -Uri $MailApi -Body $body -ContentType "application/json" `
            -Headers @{ "X-Api-Key" = $MailApiKey } | Out-Null
    }
    Write-Log "邮箱已开通 $($row.拼音账号)"
}

$rows = Import-Csv -Path $CsvPath -Encoding Default
Write-Log "本批入职 $($rows.Count) 人，来源 $CsvPath"
foreach ($r in $rows) {
    try {
        New-AdAccount $r
        New-LdapAccount $r
        New-Mailbox $r
    } catch {
        Write-Log "失败 $($r.拼音账号)：$($_.Exception.Message)"
    }
}
Write-Log "完成。请把初始口令单独告知新员工，不要写在入职邮件里。"
