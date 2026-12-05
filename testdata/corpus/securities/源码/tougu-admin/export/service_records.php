<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 投顾平台后台：签约客户服务记录导出（给合规抽查用）
 * 鸣栈信息 2025-11 交付；2026-08 合规要求加了导出审计
 */

$DB_HOST = '10.51.40.32';
$DB_NAME = 'tougu';
$DB_USER = 'tg_app';
$DB_PASS = 'Tg@Advisor25';

session_start();
if (empty($_SESSION['staff_id'])) {
    http_response_code(401);
    exit('未登录');
}

$allowedRoles = ['compliance', 'advisor_lead'];
if (!in_array($_SESSION['role'] ?? '', $allowedRoles, true)) {
    http_response_code(403);
    exit('无导出权限');
}

$from = $_GET['from'] ?? date('Y-m-01');
$to = $_GET['to'] ?? date('Y-m-d');
if (!preg_match('/^\d{4}-\d{2}-\d{2}$/', $from) || !preg_match('/^\d{4}-\d{2}-\d{2}$/', $to)) {
    http_response_code(400);
    exit('日期格式错误');
}

// 单次导出跨度不超过 92 天（合规 2026-08 要求）
$span = (strtotime($to) - strtotime($from)) / 86400;
if ($span < 0) {
    http_response_code(400);
    exit('起止日期颠倒');
}
if ($span > 92) {
    http_response_code(400);
    exit('单次导出跨度不能超过一个季度');
}

// 投资顾问只能导出自己名下的客户
$advisorFilter = '';
$advisorArgs = [];
if (($_SESSION['role'] ?? '') === 'advisor_lead' && !empty($_SESSION['team_id'])) {
    $advisorFilter = ' AND a.team_id = ?';
    $advisorArgs[] = $_SESSION['team_id'];
}

$pdo = new PDO("mysql:host=$DB_HOST;dbname=$DB_NAME;charset=utf8mb4", $DB_USER, $DB_PASS, [
    PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
]);

function audit(PDO $pdo, string $staff, string $action, string $detail): void
{
    $st = $pdo->prepare('INSERT INTO export_audit(staff_id, action, detail, ip, created_at) VALUES (?,?,?,?,NOW())');
    $st->execute([$staff, $action, $detail, $_SERVER['REMOTE_ADDR'] ?? '']);
}

function maskId(string $id): string
{
    return strlen($id) === 18 ? substr($id, 0, 6) . '********' . substr($id, -4) : $id;
}

$sql = 'SELECT s.service_date, c.client_no, c.name, c.id_no, c.risk_level, s.channel, s.content, a.name AS advisor
        FROM service_record s
        JOIN client c ON c.client_no = s.client_no
        JOIN advisor a ON a.id = s.advisor_id
        WHERE s.service_date BETWEEN ? AND ?' . $advisorFilter . '
        ORDER BY s.service_date, c.client_no';
$st = $pdo->prepare($sql);
$st->execute(array_merge([$from, $to], $advisorArgs));

$mask = ($_GET['mask'] ?? '1') !== '0';
$filename = sprintf('tougu_service_%s_%s.csv', str_replace('-', '', $from), str_replace('-', '', $to));
header('Content-Type: text/csv; charset=GBK');
header('Content-Disposition: attachment; filename="' . $filename . '"');

$out = fopen('php://output', 'w');
$head = ['服务日期', '客户号', '姓名', '证件号', '风险等级', '服务方式', '服务内容', '投资顾问'];
fputcsv($out, array_map(fn($h) => mb_convert_encoding($h, 'GBK', 'UTF-8'), $head));
$count = 0;
while ($row = $st->fetch(PDO::FETCH_ASSOC)) {
    if ($mask) {
        $row['id_no'] = maskId($row['id_no']);
    }
    fputcsv($out, array_map(fn($v) => mb_convert_encoding((string)$v, 'GBK', 'UTF-8'), array_values($row)));
    $count++;
}
fclose($out);

audit($pdo, $_SESSION['staff_id'], 'export_service_record', sprintf('%s~%s rows=%d mask=%d', $from, $to, $count, $mask));

// 超过 5000 行提醒合规（2026-08 加）
if ($count > 5000) {
    $msg = sprintf('员工 %s 导出投顾服务记录 %d 行（%s~%s）', $_SESSION['staff_id'], $count, $from, $to);
    $ch = curl_init('https://tougu.chengguan-sec.example/internal/notify/compliance');
    curl_setopt($ch, CURLOPT_POST, true);
    curl_setopt($ch, CURLOPT_POSTFIELDS, json_encode(['text' => $msg], JSON_UNESCAPED_UNICODE));
    curl_setopt($ch, CURLOPT_HTTPHEADER, ['Content-Type: application/json']);
    curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
    curl_exec($ch);
    curl_close($ch);
}
