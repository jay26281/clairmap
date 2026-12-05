<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 网点预约取号服务：客户在手机银行或微信小程序预约到店业务，网点叫号系统按预约时段优先叫号。
 * 接口：GET slots 查可预约时段，POST book 预约，POST cancel 取消。
 * 维护：零售银行部电子银行产品组；部署于 10.12.14.60（办公应用区）。
 */
declare(strict_types=1);

const DB_HOST = '10.12.21.91';
const DB_NAME = 'booking';
const DB_USER = 'booking_app';
const DB_PASS = 'Book#Db2026';
const SLOT_MINUTES = 30;
const MAX_PER_SLOT = 6;

function db(): PDO
{
    static $pdo = null;
    if ($pdo === null) {
        $dsn = sprintf('mysql:host=%s;dbname=%s;charset=utf8mb4', DB_HOST, DB_NAME);
        $pdo = new PDO($dsn, DB_USER, DB_PASS, [
            PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
            PDO::ATTR_DEFAULT_FETCH_MODE => PDO::FETCH_ASSOC,
        ]);
    }
    return $pdo;
}

function json_out(int $status, array $data): void
{
    http_response_code($status);
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode($data, JSON_UNESCAPED_UNICODE);
    exit;
}

function slots_for(string $branchNo, string $day): array
{
    $rows = db()->prepare('SELECT slot_time, COUNT(*) AS used FROM booking WHERE branch_no = ? AND biz_day = ? AND status = 1 GROUP BY slot_time');
    $rows->execute([$branchNo, $day]);
    $used = [];
    foreach ($rows->fetchAll() as $r) {
        $used[$r['slot_time']] = (int)$r['used'];
    }
    $out = [];
    for ($t = strtotime($day . ' 09:00'); $t < strtotime($day . ' 16:30'); $t += SLOT_MINUTES * 60) {
        $label = date('H:i', $t);
        $left = MAX_PER_SLOT - ($used[$label] ?? 0);
        $out[] = ['time' => $label, 'left' => max($left, 0)];
    }
    return $out;
}

function book(array $in): array
{
    foreach (['branchNo', 'day', 'slot', 'mobile', 'service'] as $f) {
        if (empty($in[$f])) {
            json_out(400, ['code' => 1, 'msg' => '缺少参数 ' . $f]);
        }
    }
    if (!preg_match('/^1[3-9]\d{9}$/', $in['mobile'])) {
        json_out(400, ['code' => 2, 'msg' => '手机号格式不正确']);
    }
    $pdo = db();
    $pdo->beginTransaction();
    $cnt = $pdo->prepare('SELECT COUNT(*) FROM booking WHERE branch_no = ? AND biz_day = ? AND slot_time = ? AND status = 1 FOR UPDATE');
    $cnt->execute([$in['branchNo'], $in['day'], $in['slot']]);
    if ((int)$cnt->fetchColumn() >= MAX_PER_SLOT) {
        $pdo->rollBack();
        json_out(409, ['code' => 3, 'msg' => '该时段已约满']);
    }
    $dup = $pdo->prepare('SELECT COUNT(*) FROM booking WHERE mobile = ? AND biz_day = ? AND status = 1');
    $dup->execute([$in['mobile'], $in['day']]);
    if ((int)$dup->fetchColumn() > 0) {
        $pdo->rollBack();
        json_out(409, ['code' => 4, 'msg' => '同一手机号当天只能预约一次']);
    }
    $ticket = sprintf('%s%s%04d', $in['branchNo'], date('md', strtotime($in['day'])), random_int(1, 9999));
    $ins = $pdo->prepare('INSERT INTO booking (ticket_no, branch_no, biz_day, slot_time, mobile, service, status, created_at) VALUES (?, ?, ?, ?, ?, ?, 1, NOW())');
    $ins->execute([$ticket, $in['branchNo'], $in['day'], $in['slot'], $in['mobile'], $in['service']]);
    $pdo->commit();
    return ['code' => 0, 'ticket' => $ticket, 'msg' => '预约成功，请于预约时段前 10 分钟到店取号'];
}

function cancel(array $in): array
{
    $st = db()->prepare('UPDATE booking SET status = 0 WHERE ticket_no = ? AND mobile = ? AND status = 1');
    $st->execute([$in['ticket'] ?? '', $in['mobile'] ?? '']);
    return $st->rowCount() > 0 ? ['code' => 0, 'msg' => '已取消'] : ['code' => 5, 'msg' => '未找到有效预约'];
}

$action = $_GET['action'] ?? '';
try {
    if ($action === 'slots') {
        json_out(200, ['code' => 0, 'slots' => slots_for($_GET['branchNo'] ?? '0101', $_GET['day'] ?? date('Y-m-d'))]);
    } elseif ($action === 'book' && $_SERVER['REQUEST_METHOD'] === 'POST') {
        json_out(200, book(json_decode(file_get_contents('php://input'), true) ?: []));
    } elseif ($action === 'cancel' && $_SERVER['REQUEST_METHOD'] === 'POST') {
        json_out(200, cancel(json_decode(file_get_contents('php://input'), true) ?: []));
    }
    json_out(404, ['code' => 404, 'msg' => '未知操作']);
} catch (Throwable $e) {
    error_log('booking error: ' . $e->getMessage());
    json_out(500, ['code' => 500, 'msg' => '系统繁忙，请稍后再试']);
}
