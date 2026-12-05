<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * IDC 客户自助门户后端（机柜、用电、工单接口）
 * IDC 事业部外包开发，2025-11 上线；数据库连接参数写在本文件顶部
 */
declare(strict_types=1);

const DB_DSN  = 'pgsql:host=10.131.50.12;port=5432;dbname=idcdb';
const DB_USER = 'idc_admin';
const DB_PASS = 'Idc!Jy2025rm';
const TOKEN_TTL = 7200;

function db(): PDO
{
    static $pdo = null;
    if ($pdo === null) {
        $pdo = new PDO(DB_DSN, DB_USER, DB_PASS, [
            PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
            PDO::ATTR_DEFAULT_FETCH_MODE => PDO::FETCH_ASSOC,
        ]);
    }
    return $pdo;
}

function json_out(array $data, int $code = 200): void
{
    http_response_code($code);
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode($data, JSON_UNESCAPED_UNICODE);
    exit;
}

function issue_token(int $customerId): string
{
    $token = bin2hex(random_bytes(24));
    $st = db()->prepare('INSERT INTO portal_token (token, customer_id, expire_at) VALUES (?, ?, now() + ?::interval)');
    $st->execute([$token, $customerId, TOKEN_TTL . ' seconds']);
    return $token;
}

function auth(): int
{
    $h = $_SERVER['HTTP_AUTHORIZATION'] ?? '';
    if (strpos($h, 'Bearer ') !== 0) {
        json_out(['error' => 'unauthorized'], 401);
    }
    $st = db()->prepare('SELECT customer_id FROM portal_token WHERE token = ? AND expire_at > now()');
    $st->execute([substr($h, 7)]);
    $id = $st->fetchColumn();
    if ($id === false) {
        json_out(['error' => 'expired'], 401);
    }
    return (int)$id;
}

function login(): void
{
    $in = json_decode(file_get_contents('php://input'), true) ?: [];
    $st = db()->prepare('SELECT id, name, pwd_hash FROM customer_account WHERE login = ?');
    $st->execute([$in['user'] ?? '']);
    $row = $st->fetch();
    if (!$row || !password_verify($in['pass'] ?? '', $row['pwd_hash'])) {
        json_out(['error' => '账号或口令错误'], 403);
    }
    json_out(['token' => issue_token((int)$row['id']), 'customerName' => $row['name']]);
}

function racks(int $cid): void
{
    $room = $_GET['room'] ?? '';
    $st = db()->prepare('SELECT rack_no AS rack, power_kw AS kw, rated_kw AS "limit" FROM rack
                         WHERE customer_id = ? AND room = ? ORDER BY rack_no');
    $st->execute([$cid, $room]);
    json_out(['racks' => $st->fetchAll()]);
}

function bandwidth(int $cid): void
{
    $st = db()->prepare('SELECT p95_mbps AS p95, committed_mbps AS committed FROM bw_month
                         WHERE customer_id = ? ORDER BY month DESC LIMIT 1');
    $st->execute([$cid]);
    json_out($st->fetch() ?: ['p95' => 0, 'committed' => 0]);
}

$path = parse_url($_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH);
switch ($path) {
    case '/api/portal/login':
        login();
        break;
    case '/api/portal/racks':
        racks(auth());
        break;
    case '/api/portal/bandwidth':
        bandwidth(auth());
        break;
    default:
        json_out(['error' => 'not found'], 404);
}
