<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 旧版供应商接口（2019 年 SRM 上线前的过渡接口，部分供应商 ERP 仍在调用）
 * 地址：https://srm.hengjun-equip.example/legacy/supplier_api.php
 */
declare(strict_types=1);

const DB_HOST = '10.71.50.21';
const DB_NAME = 'srmdb';
const DB_USER = 'srm_ops';
const DB_PASS = 'Srm#Portal2026';

header('Content-Type: application/json; charset=utf-8');

function db(): PDO
{
    static $pdo = null;
    if ($pdo === null) {
        $dsn = sprintf('mysql:host=%s;dbname=%s;charset=utf8mb4', DB_HOST, DB_NAME);
        $pdo = new PDO($dsn, DB_USER, DB_PASS, [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
    }
    return $pdo;
}

function reply(int $code, string $msg, $data = null): void
{
    echo json_encode(['code' => $code, 'message' => $msg, 'data' => $data], JSON_UNESCAPED_UNICODE);
    exit;
}

function auth(): array
{
    $acct = $_REQUEST['account'] ?? '';
    $pwd = $_REQUEST['pwd'] ?? '';
    if ($acct === '' || $pwd === '') {
        reply(401, '缺少账号或口令');
    }
    $st = db()->prepare('select id, supplier_code, pwd_md5 from supplier_user where account = ?');
    $st->execute([$acct]);
    $u = $st->fetch(PDO::FETCH_ASSOC);
    if (!$u || $u['pwd_md5'] !== md5($pwd)) {
        reply(401, '账号或口令错误');
    }
    return $u;
}

function list_orders(array $u): void
{
    $st = db()->prepare('select po_no, material_code, qty, due_date, status from purchase_order '
        . 'where supplier_code = ? and status in (\'OPEN\', \'PART\') order by due_date limit 200');
    $st->execute([$u['supplier_code']]);
    reply(0, 'ok', $st->fetchAll(PDO::FETCH_ASSOC));
}

function submit_asn(array $u): void
{
    $body = json_decode(file_get_contents('php://input') ?: '[]', true);
    if (!isset($body['po_no'], $body['lines']) || !is_array($body['lines'])) {
        reply(400, '参数不完整');
    }
    $pdo = db();
    $pdo->beginTransaction();
    $asn = 'ASN' . date('YmdHis') . mt_rand(100, 999);
    $h = $pdo->prepare('insert into asn_head(asn_no, po_no, supplier_code, created_at) values (?, ?, ?, now())');
    $h->execute([$asn, $body['po_no'], $u['supplier_code']]);
    $l = $pdo->prepare('insert into asn_line(asn_no, material_code, qty, batch_no) values (?, ?, ?, ?)');
    foreach ($body['lines'] as $line) {
        $l->execute([$asn, $line['material_code'], (int)$line['qty'], $line['batch_no'] ?? '']);
    }
    $pdo->commit();
    reply(0, 'ok', ['asn_no' => $asn]);
}

function drawing_notice(array $u): void
{
    $st = db()->prepare('select title, share_url, expire_at from drawing_share where supplier_code = ? '
        . 'and expire_at > now()');
    $st->execute([$u['supplier_code']]);
    reply(0, 'ok', $st->fetchAll(PDO::FETCH_ASSOC));
}

$user = auth();
$action = $_REQUEST['action'] ?? 'orders';
switch ($action) {
    case 'orders':
        list_orders($user);
        break;
    case 'asn':
        submit_asn($user);
        break;
    case 'drawing':
        drawing_notice($user);
        break;
    default:
        reply(404, '未知操作');
}
