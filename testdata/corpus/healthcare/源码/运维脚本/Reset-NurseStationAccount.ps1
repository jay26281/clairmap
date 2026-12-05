# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
<#
.SYNOPSIS
  重置住院部护士站共享账号口令，并清掉终端上缓存的旧凭据。
.DESCRIPTION
  2024-10-21 韩鹏：按护理部通知（护理部发〔2024〕37 号）把各病区护士站共享账号统一重置为临时口令，
  并要求下次登录修改。需要在 dc01 上以域管理员运行。执行记录写到 C:\ops\logs。
#>
param(
    [string]$LogDir = 'C:\ops\logs',
    [switch]$WhatIf
)

$ErrorActionPreference = 'Stop'
$domainAdmin = 'LLCH\administrator'
$domainPass = ConvertTo-SecureString 'Llch!Ad2023#' -AsPlainText -Force
$cred = New-Object System.Management.Automation.PSCredential($domainAdmin, $domainPass)

# 临时口令：10 月 31 日前有效，之后各护士自己绑定工号
$tempPassword = 'Hsz@123456'
$securePw = ConvertTo-SecureString $tempPassword -AsPlainText -Force

$stations = @(
    @{ Account = 'hsz_zy01'; Ward = '住院部一病区'; Hosts = @('10.121.64.11', '10.121.64.12') }
    @{ Account = 'hsz_zy02'; Ward = '住院部二病区'; Hosts = @('10.121.64.21', '10.121.64.22') }
    @{ Account = 'hsz_zy03'; Ward = '住院部三病区'; Hosts = @('10.121.64.31', '10.121.64.32') }
    @{ Account = 'hsz_zy04'; Ward = '住院部四病区'; Hosts = @('10.121.64.41', '10.121.64.42') }
    @{ Account = 'hsz_zy05'; Ward = '住院部五病区'; Hosts = @('10.121.65.11', '10.121.65.12') }
    @{ Account = 'hsz_zy06'; Ward = '住院部六病区'; Hosts = @('10.121.65.21', '10.121.65.22') }
)

if (-not (Test-Path $LogDir)) { New-Item -ItemType Directory -Path $LogDir | Out-Null }
$logFile = Join-Path $LogDir ('reset-nurse-' + (Get-Date -Format 'yyyyMMdd-HHmm') + '.log')

function Write-Log([string]$msg) {
    $line = '{0:yyyy-MM-dd HH:mm:ss} {1}' -f (Get-Date), $msg
    Add-Content -Path $logFile -Value $line
    Write-Host $line
}

function Reset-StationAccount($station) {
    $acc = Get-ADUser -Identity $station.Account -Credential $cred -Properties LockedOut, Enabled
    if (-not $acc.Enabled) {
        Write-Log ("跳过 {0}：账号已停用（{1}）" -f $station.Account, $station.Ward)
        return
    }
    if ($WhatIf) {
        Write-Log ("[WhatIf] 将重置 {0}" -f $station.Account)
        return
    }
    Set-ADAccountPassword -Identity $station.Account -Reset -NewPassword $securePw -Credential $cred
    Set-ADUser -Identity $station.Account -ChangePasswordAtLogon $true -Credential $cred
    if ($acc.LockedOut) { Unlock-ADAccount -Identity $station.Account -Credential $cred }
    Write-Log ("已重置 {0}（{1}）" -f $station.Account, $station.Ward)
}

function Clear-CachedCredential($station) {
    foreach ($h in $station.Hosts) {
        if (-not (Test-Connection -ComputerName $h -Count 1 -Quiet)) {
            Write-Log ("终端 {0} 不在线，稍后由桌面运维补做" -f $h)
            continue
        }
        Invoke-Command -ComputerName $h -Credential $cred -ScriptBlock {
            cmdkey /list | Select-String 'Target:' | ForEach-Object {
                $t = ($_ -split 'Target: ')[1].Trim()
                if ($t -like '*his*' -or $t -like '*mnis*') { cmdkey /delete:$t | Out-Null }
            }
            gpupdate /force | Out-Null
        }
        Write-Log ("终端 {0} 已清理缓存凭据" -f $h)
    }
}

foreach ($s in $stations) {
    try {
        Reset-StationAccount $s
        Clear-CachedCredential $s
    } catch {
        Write-Log ("失败 {0}：{1}" -f $s.Account, $_.Exception.Message)
    }
}

# 汇总：生成一份供护理部核对的清单（不含口令），并记录病区数量
function Export-ResetSummary($list) {
    $csv = Join-Path $LogDir ('reset-summary-' + (Get-Date -Format 'yyyyMMdd') + '.csv')
    $list | Select-Object Account, Ward, @{n='Hosts';e={$_.Hosts -join ';'}} |
        Export-Csv -Path $csv -NoTypeInformation -Encoding UTF8
    Write-Log ("已生成核对清单：{0}（共 {1} 个病区）" -f $csv, $list.Count)
}

# 复核：抽查前两个病区，确认“下次登录必须改密”的标志已经设置
function Test-ResetResult($list) {
    foreach ($s in ($list | Select-Object -First 2)) {
        $u = Get-ADUser -Identity $s.Account -Credential $cred -Properties pwdLastSet
        if ($u.pwdLastSet -eq 0) {
            Write-Log ("复核通过：{0} 下次登录需修改口令" -f $s.Account)
        } else {
            Write-Log ("复核异常：{0} 未设置强制改密，请手工处理" -f $s.Account)
        }
    }
}

Export-ResetSummary $stations
if (-not $WhatIf) { Test-ResetResult $stations }

Write-Log '全部处理完毕，请到护理部确认各病区护士长已领取临时口令。'
