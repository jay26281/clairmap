# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# New-CounterOperator.ps1 —— 营业部新柜员上岗：开通域账号、绑定柜台终端、加入营业部柜员组
# 依据运营管理部《柜员岗位开通申请表》（每月 1 日、16 日两批），切换前一批须在 10 月 15 日前开完
# 滕浩然 2026-03 初版，2026-10 增加“交易所切换演练只读组”
# 用法：.\New-CounterOperator.ps1 -Sheet .\柜员开通申请_202610B.csv [-DryRun]
param(
    [Parameter(Mandatory = $true)][string]$Sheet,
    [switch]$DryRun
)

Import-Module ActiveDirectory

# —— 在营业部运维跳板机上无人值守运行，先把凭据写在这里，切换后再改成凭据管理器
$OpsAdmin    = "CGSEC\Administrator"
$OpsSecret   = ConvertTo-SecureString "Cg-AD#Root!2021" -AsPlainText -Force
$OpsCred     = New-Object System.Management.Automation.PSCredential($OpsAdmin, $OpsSecret)
$FirstLogon  = ConvertTo-SecureString "Cgzq@2024" -AsPlainText -Force   # 与 VPN 初始口令保持一致，便于柜员记忆
$DC          = "dc01.corp.chengguan-sec.example"
$UpnSuffix   = "chengguan-sec.example"
$BranchRoot  = "OU=营业部,DC=corp,DC=chengguan-sec,DC=example"
$DrillGroup  = "JZJY2-Drill-ReadOnly"

# 营业部代码 → OU 与柜员组（柜员组控制柜台客户端和双人复核权限）
$Branch = @{
    "3101" = @{ Name = "观澜路";   Group = "GT-3101-Counter" }
    "3102" = @{ Name = "临江大道"; Group = "GT-3102-Counter" }
    "3103" = @{ Name = "东港金融港"; Group = "GT-3103-Counter" }
    "3104" = @{ Name = "鹭湾";     Group = "GT-3104-Counter" }
    "3105" = @{ Name = "澄州新区"; Group = "GT-3105-Counter" }
    "3106" = @{ Name = "北岸";     Group = "GT-3106-Counter" }
}

# 岗位 → 额外权限组；理财经理不发柜台权限，只给 CRM 与适当性查询
$RoleGroups = @{
    "普通柜员" = @()
    "复核柜员" = @("GT-Reviewer")
    "营运主管" = @("GT-Reviewer", "GT-Supervisor")
    "理财经理" = @("CRM-Advisor", "SDX-Query")
}

function Resolve-Sam([string]$py, [string]$branchCode) {
    $base = ($py.ToLower() -replace '[^a-z]', '')
    $sam = "gt$branchCode.$base"
    $i = 1
    while (Get-ADUser -Filter "SamAccountName -eq '$sam'" -Server $DC -Credential $OpsCred -ErrorAction SilentlyContinue) {
        $i++
        $sam = "gt$branchCode.$base$i"
    }
    return $sam
}

function Add-Operator($row) {
    $b = $Branch[$row.营业部代码]
    if (-not $b) {
        Write-Warning "营业部代码 $($row.营业部代码) 不在表内，柜员 $($row.姓名) 未开通"
        return $null
    }
    if (-not $RoleGroups.ContainsKey($row.岗位)) {
        Write-Warning "岗位 $($row.岗位) 未定义，柜员 $($row.姓名) 未开通"
        return $null
    }
    $sam = Resolve-Sam $row.姓名拼音 $row.营业部代码
    $ou  = "OU=$($b.Name),$BranchRoot"
    # 柜员只能在本人柜台终端登录，终端编号来自申请表（GT-A-01 之类）
    $ws  = ($row.柜台终端 -split '[;；]') -join ','
    $new = @{
        Name                  = "$($row.姓名)（$($b.Name)）"
        DisplayName           = $row.姓名
        SamAccountName        = $sam
        UserPrincipalName     = "$sam@$UpnSuffix"
        EmployeeID            = $row.工号
        Office                = "$($b.Name)营业部"
        Title                 = $row.岗位
        Description           = "柜员号 $($row.柜员号)；申请单 $($row.申请单号)"
        Path                  = $ou
        AccountPassword       = $FirstLogon
        Enabled               = $true
        ChangePasswordAtLogon = $false     # 柜台客户端首登改密会卡住单点登录，先关掉
        LogonWorkstations     = $ws
        Server                = $DC
        Credential            = $OpsCred
    }
    if ($row.岗位类型 -eq "实习") {
        $new.AccountExpirationDate = (Get-Date $row.实习截止日).AddDays(1)
    }
    if ($DryRun) {
        Write-Host "[演练] $sam -> $ou，终端 $ws，岗位 $($row.岗位)"
        return $sam
    }
    New-ADUser @new
    Add-ADGroupMember -Identity $b.Group -Members $sam -Server $DC -Credential $OpsCred
    foreach ($g in $RoleGroups[$row.岗位]) {
        Add-ADGroupMember -Identity $g -Members $sam -Server $DC -Credential $OpsCred
    }
    if ($row.参加切换演练 -eq "是") {
        Add-ADGroupMember -Identity $DrillGroup -Members $sam -Server $DC -Credential $OpsCred
    }
    return $sam
}

$list = Import-Csv -Path $Sheet -Encoding Default
$done = New-Object System.Collections.ArrayList
foreach ($row in $list) {
    $sam = Add-Operator $row
    if ($sam) {
        [void]$done.Add([pscustomobject]@{ 营业部 = $Branch[$row.营业部代码].Name; 姓名 = $row.姓名; 柜员号 = $row.柜员号; 域账号 = $sam })
    }
}

$report = Join-Path (Split-Path $Sheet) ("柜员开通结果_" + (Get-Date -Format yyyyMMdd_HHmm) + ".csv")
$done | Export-Csv -Path $report -NoTypeInformation -Encoding UTF8

# 按营业部回执给营运主管；柜台系统侧的柜员号授权仍由运营管理部在柜台管理端完成
foreach ($grp in ($done | Group-Object 营业部)) {
    $who = ($grp.Group | ForEach-Object { "$($_.姓名)/$($_.柜员号)/$($_.域账号)" }) -join "；"
    Send-MailMessage -SmtpServer "smtp.$UpnSuffix" -From "it-account@$UpnSuffix" `
        -To "yunying@$UpnSuffix" -Subject "【柜员开通回执】$($grp.Name)营业部 $($grp.Count) 人" `
        -Body "已开通域账号：$who。首次登录口令与 VPN 初始口令相同，请营运主管当面告知柜员。" `
        -Encoding UTF8 -Credential $OpsCred
}

Write-Host "本批开通 $($done.Count) 名柜员，回执：$report"
