# 清掉运行器镜像自带的机器级转储配置（只在一次性的托管运行器上用，会改 HKLM；开发机上只许带 -DryRun 跑）。
#
# 为什么要清：windows-2022 托管运行器的镜像带着机器级的本地转储（LocalDumps）。这种配置不归当前用户的 WER 排除登记管，
# 产品在这样的机器上照规范判 L0（d）、缺省不启动 worker（docs/specs/sandbox.md 第 3.6 节）——判定本身没错，但“正常机器”
# 的用例（等级 L3、敌意 worker 不留转储）前提就不成立了。先把镜像原有的配置打印出来备查，再清掉；清不干净就失败，
# 不让后面的用例在说不清的环境里跑。
#
# -DryRun：只打印现有的配置与将要做的改动，什么都不改（用来在开发机上检查脚本本身）。
param([switch] $DryRun)

$ErrorActionPreference = 'Stop'

$localDumps = 'HKLM:\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps'
$aedebugKeys = @(
  'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\AeDebug',
  'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows NT\CurrentVersion\AeDebug'
)

function Test-AutoDebugger([string] $key) {
  if (-not (Test-Path $key)) { return $false }
  $values = Get-ItemProperty -Path $key
  return [bool]$values.Debugger -and ("$($values.Auto)" -eq '1')
}

Write-Host '现有的配置：'
foreach ($key in @($localDumps) + $aedebugKeys) {
  if (Test-Path $key) {
    # reg.exe 的写法没有冒号（HKLM\...）；用字符串替换，不用正则，免得反斜杠要转义。
    reg query $key.Replace('HKLM:', 'HKLM') /s
  } else {
    Write-Host "$key 不存在"
  }
}

if (Test-Path $localDumps) {
  if ($DryRun) {
    Write-Host "（演练）会删除 $localDumps"
  } else {
    Remove-Item -Recurse -Force $localDumps
    Write-Host "已删除 $localDumps"
  }
}
foreach ($key in $aedebugKeys) {
  if (Test-AutoDebugger $key) {
    # 只关自动启动，调试器的登记留着：Debugger 在而 Auto 不为 1 时产品只报告，不影响等级。
    if ($DryRun) {
      Write-Host "（演练）会把 $key 的 Auto 设为 0"
    } else {
      Set-ItemProperty -Path $key -Name Auto -Value '0'
      Write-Host "已把 $key 的 Auto 设为 0"
    }
  }
}

if ($DryRun) {
  Write-Host '演练结束，没有改动。'
  exit 0
}
if (Test-Path $localDumps) { throw "$localDumps 还在" }
foreach ($key in $aedebugKeys) {
  if (Test-AutoDebugger $key) { throw "$key 仍是自动启动的事后调试器" }
}
Write-Host '机器级的转储配置已清掉。'
exit 0
