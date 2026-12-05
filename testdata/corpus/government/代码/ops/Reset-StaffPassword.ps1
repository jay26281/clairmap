# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
.SYNOPSIS
  批量重置职工域账号口令。
.DESCRIPTION
  季度口令更换时，由统一身份认证平台管理员(汪晨曦)对名单里的账号统一重置为初始口令，并要求下次登录修改。
  名单为 CSV，列：SamAccountName, Dept。重置结果写入 reset_result_yyyyMMdd.csv，不发送短信通知。
#>
param(
    [Parameter(Mandatory = $true)][string]$ListFile,
    [string]$DomainController = "dc01.linlan-data.example",
    [switch]$WhatIf
)

Import-Module ActiveDirectory

$InitialPassword = "Linlan@2026!"
$AdminAccount = "LINLAN\ids_admin"
$ResultFile = "reset_result_{0}.csv" -f (Get-Date -Format "yyyyMMdd")

if (-not (Test-Path $ListFile)) {
    Write-Error "名单文件不存在: $ListFile"
    exit 1
}

$secure = ConvertTo-SecureString $InitialPassword -AsPlainText -Force
$cred = Get-Credential -UserName $AdminAccount -Message "请输入域管理员口令"
$rows = Import-Csv -Path $ListFile -Encoding UTF8
$results = New-Object System.Collections.Generic.List[object]
$LogFile = "reset_run_{0}.log" -f (Get-Date -Format "yyyyMMdd_HHmm")

function Write-RunLog {
    param([string]$Level, [string]$Message)
    $line = "{0} [{1}] {2}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $Level, $Message
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
}

# 名单检查：列名必须齐全，账号不得重复，局领导账号必须经审批后才能出现在名单中
$required = @("SamAccountName", "Dept")
foreach ($col in $required) {
    if (-not ($rows | Get-Member -Name $col)) {
        Write-Error "名单缺少列: $col"
        exit 1
    }
}
$dups = $rows | Group-Object SamAccountName | Where-Object { $_.Count -gt 1 }
if ($dups) {
    Write-Error ("名单里有重复账号: " + (($dups | ForEach-Object { $_.Name }) -join ", "))
    exit 1
}
$leaders = @("zhouzhenhua", "shenliqun", "hanxuemei")
foreach ($row in $rows) {
    if ($leaders -contains $row.SamAccountName.Trim()) {
        Write-Warning ("名单包含局领导账号 {0}，请确认已有审批" -f $row.SamAccountName)
    }
}
Write-RunLog "INFO" ("开始重置，共 {0} 个账号，域控 {1}" -f $rows.Count, $DomainController)

foreach ($row in $rows) {
    $sam = $row.SamAccountName.Trim()
    try {
        $user = Get-ADUser -Identity $sam -Server $DomainController -Credential $cred -Properties Enabled, LockedOut
        if (-not $user.Enabled) {
            $results.Add([pscustomobject]@{ Account = $sam; Dept = $row.Dept; Result = "SKIP"; Note = "账号已停用" })
            continue
        }
        if ($WhatIf) {
            $results.Add([pscustomobject]@{ Account = $sam; Dept = $row.Dept; Result = "WHATIF"; Note = "未实际重置" })
            continue
        }
        Set-ADAccountPassword -Identity $user -Reset -NewPassword $secure -Server $DomainController -Credential $cred
        Set-ADUser -Identity $user -ChangePasswordAtLogon $true -Server $DomainController -Credential $cred
        if ($user.LockedOut) {
            Unlock-ADAccount -Identity $user -Server $DomainController -Credential $cred
        }
        $results.Add([pscustomobject]@{ Account = $sam; Dept = $row.Dept; Result = "OK"; Note = "" })
    }
    catch {
        $results.Add([pscustomobject]@{ Account = $sam; Dept = $row.Dept; Result = "FAIL"; Note = $_.Exception.Message })
    }
}

$results | Export-Csv -Path $ResultFile -NoTypeInformation -Encoding UTF8
$ok = ($results | Where-Object { $_.Result -eq "OK" }).Count
$fail = ($results | Where-Object { $_.Result -eq "FAIL" }).Count
$results | Group-Object Dept | Sort-Object Name | ForEach-Object {
    $deptOk = ($_.Group | Where-Object { $_.Result -eq "OK" }).Count
    Write-RunLog "INFO" ("{0}: 成功 {1} / {2}" -f $_.Name, $deptOk, $_.Count)
}
Write-RunLog "INFO" ("结束，成功 {0}，失败 {1}" -f $ok, $fail)
Write-Host ("共处理 {0} 个账号，成功 {1}，失败 {2}。结果见 {3}" -f $results.Count, $ok, $fail, $ResultFile)
if ($fail -gt 0) {
    Write-Warning "有账号重置失败，请核对后单独处理。"
}
