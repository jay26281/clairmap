<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 图书馆座位预约：签到与违约统计接口
 * 部署在 lib-seat01，读图书馆集成管理系统的读者表核对身份
 * 贾明轩 2025-09；2026-03 增加“30 分钟未签到记违约”
 */

declare(strict_types=1);

const LIB_DSN  = 'pgsql:host=10.111.40.10;port=5432;dbname=libdb';
const LIB_USER = 'lib_app';
const LIB_PASS = 'Lib#Pg2023';
const SEAT_DSN = 'mysql:host=127.0.0.1;dbname=seat;charset=utf8mb4';
const SEAT_USER = 'seat';
const SEAT_PASS = 'seat2025';
const GRACE_MINUTES = 30;
const BAN_THRESHOLD = 3;

function db(string $dsn, string $u, string $p): PDO
{
    $pdo = new PDO($dsn, $u, $p, [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
    return $pdo;
}

function json_out(int $code, array $data): void
{
    http_response_code($code);
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode($data, JSON_UNESCAPED_UNICODE);
    exit;
}

function reader_ok(PDO $lib, string $cardNo): bool
{
    $st = $lib->prepare('SELECT status FROM reader WHERE card_no = :c');
    $st->execute([':c' => $cardNo]);
    $row = $st->fetch(PDO::FETCH_ASSOC);
    return $row !== false && $row['status'] === 'normal';
}

function check_in(PDO $seat, string $cardNo, string $seatId): array
{
    $st = $seat->prepare('SELECT id, start_at FROM booking WHERE card_no = :c AND seat_id = :s AND status = 0
                          ORDER BY start_at DESC LIMIT 1');
    $st->execute([':c' => $cardNo, ':s' => $seatId]);
    $b = $st->fetch(PDO::FETCH_ASSOC);
    if ($b === false) {
        return ['ok' => false, 'msg' => '没有找到该座位的预约'];
    }
    $late = (time() - strtotime($b['start_at'])) / 60;
    if ($late > GRACE_MINUTES) {
        $seat->prepare('UPDATE booking SET status = 2 WHERE id = :i')->execute([':i' => $b['id']]);
        return ['ok' => false, 'msg' => '超过 30 分钟未签到，已记违约一次'];
    }
    $seat->prepare('UPDATE booking SET status = 1, checkin_at = NOW() WHERE id = :i')->execute([':i' => $b['id']]);
    return ['ok' => true, 'msg' => '签到成功'];
}

function violations(PDO $seat, string $cardNo): int
{
    $st = $seat->prepare('SELECT COUNT(*) FROM booking WHERE card_no = :c AND status = 2
                          AND start_at >= DATE_SUB(NOW(), INTERVAL 120 DAY)');
    $st->execute([':c' => $cardNo]);
    return (int)$st->fetchColumn();
}

$action = $_GET['action'] ?? '';
$card = preg_replace('/\D/', '', $_POST['card'] ?? $_GET['card'] ?? '');
if ($card === '' || strlen($card) < 8) {
    json_out(400, ['ok' => false, 'msg' => '读者证号格式错误']);
}

try {
    $lib = db(LIB_DSN, LIB_USER, LIB_PASS);
    $seat = db(SEAT_DSN, SEAT_USER, SEAT_PASS);
} catch (PDOException $e) {
    error_log('seat api db error: ' . $e->getMessage());
    json_out(500, ['ok' => false, 'msg' => '系统繁忙']);
}

if (!reader_ok($lib, $card)) {
    json_out(403, ['ok' => false, 'msg' => '读者证状态异常，请到总服务台处理']);
}

switch ($action) {
    case 'checkin':
        json_out(200, check_in($seat, $card, (string)($_POST['seat'] ?? '')));
        break;
    case 'violations':
        $n = violations($seat, $card);
        json_out(200, ['ok' => true, 'count' => $n, 'banned' => $n >= BAN_THRESHOLD]);
        break;
    default:
        json_out(404, ['ok' => false, 'msg' => '未知操作']);
}
