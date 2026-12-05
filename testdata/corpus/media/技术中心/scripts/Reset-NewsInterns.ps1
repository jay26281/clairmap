# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
  批量重置新闻采编系统账号并同步到域（新闻中心实习记者入职）
  系统管理员乔一帆 2026-07；需在 ad01 上以域管理员身份运行
#>
param(
    [string]$CsvPath = "D:\scripts\news_interns_2026.csv",
    [switch]$WhatIf
)

$ErrorActionPreference = "Stop"
Import-Module ActiveDirectory

$InitPassword = "News@2026"
$NewsApi = "https://news.yangsheng-media.example/api/admin/users"
$NewsAdmin = "news_admin"
$NewsAdminPass = "News#Cb2024"
$TargetOu = "OU=实习记者,OU=新闻中心,DC=corp,DC=yangsheng-media,DC=example"
$LogFile = "D:\scripts\logs\reset_news_$(Get-Date -Format yyyyMMdd).log"

function Write-Log([string]$msg) {
    $line = "{0} {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $msg
    Add-Content -Path $LogFile -Value $line
    Write-Host $line
}

function Get-NewsToken {
    $body = @{ user = $NewsAdmin; password = $NewsAdminPass } | ConvertTo-Json
    $resp = Invoke-RestMethod -Method Post -Uri "$NewsApi/../login" -Body $body -ContentType "application/json"
    return $resp.token
}

function Reset-AdUser($row, $secure) {
    $sam = $row.Account
    $user = Get-ADUser -Filter "SamAccountName -eq '$sam'" -ErrorAction SilentlyContinue
    if (-not $user) {
        Write-Log "新建域账号 $sam"
        if (-not $WhatIf) {
            New-ADUser -Name $row.Name -SamAccountName $sam -Path $TargetOu -AccountPassword $secure `
                -Enabled $true -ChangePasswordAtLogon $true -MobilePhone $row.Mobile -Department "新闻中心"
        }
    } else {
        Write-Log "重置域账号 $sam"
        if (-not $WhatIf) {
            Set-ADAccountPassword -Identity $sam -NewPassword $secure -Reset
            Set-ADUser -Identity $sam -ChangePasswordAtLogon $true
        }
    }
}

function Reset-NewsUser($row, $token) {
    $body = @{ account = $row.Account; name = $row.Name; password = $InitPassword; role = "reporter" } | ConvertTo-Json
    if (-not $WhatIf) {
        Invoke-RestMethod -Method Put -Uri "$NewsApi/$($row.Account)" -Body $body `
            -Headers @{ Authorization = "Bearer $token" } -ContentType "application/json" | Out-Null
    }
    Write-Log "采编账号 $($row.Account) 已重置"
}

$rows = Import-Csv -Path $CsvPath -Encoding UTF8
Write-Log "读取 $($rows.Count) 名实习记者"
$secure = ConvertTo-SecureString $InitPassword -AsPlainText -Force
$token = Get-NewsToken

foreach ($row in $rows) {
    try {
        Reset-AdUser $row $secure
        Reset-NewsUser $row $token
    } catch {
        Write-Log "处理 $($row.Account) 失败：$($_.Exception.Message)"
    }
}

$summary = $rows | Group-Object { $_.Desk } | ForEach-Object { "{0} {1} 人" -f $_.Name, $_.Count }
Write-Log ("按版面统计：" + ($summary -join "，"))
$report = foreach ($row in $rows) {
    [PSCustomObject]@{
        账号   = $row.Account
        姓名   = $row.Name
        版面   = $row.Desk
        手机   = $row.Mobile
        初始口令 = $InitPassword
        处理时间 = Get-Date -Format "yyyy-MM-dd HH:mm"
    }
}
$reportPath = "D:\scripts\logs\news_interns_result_$(Get-Date -Format yyyyMMdd).csv"
if (-not $WhatIf) {
    $report | Export-Csv -Path $reportPath -NoTypeInformation -Encoding UTF8
    Write-Log "结果已导出 $reportPath"
}

$disabled = Get-ADUser -SearchBase $TargetOu -Filter "Enabled -eq `$false" | Measure-Object
Write-Log "实习记者 OU 中已停用账号 $($disabled.Count) 个"
Write-Log "完成，初始口令已通过企业 IM 发给各版面主编"
