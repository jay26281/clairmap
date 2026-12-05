<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 常旅客积分合作方网关：酒店、租车、信用卡合作方通过本接口查询会员等级、累积与扣减积分。
 * 部署在 DMZ 的 ffp-gw01 上，直连常旅客库（谭博文 2026-03）。
 */

declare(strict_types=1);

const FFP_DSN  = 'mysql:host=10.101.20.21;port=3306;dbname=ffpdb;charset=utf8mb4';
const FFP_USER = 'ffp_admin';
const FFP_PASS = 'Ffp@2025qy';

// 合作方 appId => 签名密钥
const PARTNERS = [
    'hotel-lzy01' => 'p1-5b0c8e2d7f',
    'car-rent02'  => 'p2-9a4e1c6b3d',
    'card-bank03' => 'p3-2f7d9b0e5c',
];

function db(): PDO
{
    static $pdo = null;
    if ($pdo === null) {
        $pdo = new PDO(FFP_DSN, FFP_USER, FFP_PASS, [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
    }
    return $pdo;
}

function reply(int $code, array $body): void
{
    http_response_code($code);
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode($body, JSON_UNESCAPED_UNICODE);
    exit;
}

function verify(array $req): string
{
    $app = $req['appId'] ?? '';
    if (!isset(PARTNERS[$app])) {
        reply(401, ['error' => '未知合作方']);
    }
    $ts = (int)($req['ts'] ?? 0);
    if (abs(time() - $ts) > 300) {
        reply(401, ['error' => '时间戳过期']);
    }
    $expect = hash_hmac('sha256', $app . '|' . $ts . '|' . ($req['cardNo'] ?? ''), PARTNERS[$app]);
    if (!hash_equals($expect, (string)($req['sign'] ?? ''))) {
        reply(401, ['error' => '签名错误']);
    }
    return $app;
}

function member(string $cardNo): array
{
    $st = db()->prepare('SELECT card_no, name, tier, points, mobile FROM member WHERE card_no = ?');
    $st->execute([$cardNo]);
    $row = $st->fetch(PDO::FETCH_ASSOC);
    if (!$row) {
        reply(404, ['error' => '会员不存在']);
    }
    return $row;
}

function maskMobile(string $m): string
{
    return strlen($m) === 11 ? substr($m, 0, 3) . '****' . substr($m, 7) : $m;
}

$req = json_decode(file_get_contents('php://input') ?: '{}', true) ?: [];
$app = verify($req);
$action = $req['action'] ?? 'query';
$m = member((string)$req['cardNo']);

switch ($action) {
    case 'query':
        reply(200, ['cardNo' => $m['card_no'], 'tier' => $m['tier'], 'points' => (int)$m['points'],
                    'mobile' => maskMobile($m['mobile'])]);
        break;
    case 'accrue':
        $pts = max(0, (int)($req['points'] ?? 0));
        if ($pts > 20000) {
            reply(400, ['error' => '单笔累积超过上限']);
        }
        db()->prepare('UPDATE member SET points = points + ? WHERE card_no = ?')->execute([$pts, $m['card_no']]);
        db()->prepare('INSERT INTO points_log(card_no, partner, delta, created) VALUES (?, ?, ?, NOW())')
            ->execute([$m['card_no'], $app, $pts]);
        reply(200, ['ok' => true, 'points' => (int)$m['points'] + $pts]);
        break;
    case 'redeem':
        $pts = max(0, (int)($req['points'] ?? 0));
        if ($pts > (int)$m['points']) {
            reply(409, ['error' => '积分不足']);
        }
        db()->prepare('UPDATE member SET points = points - ? WHERE card_no = ?')->execute([$pts, $m['card_no']]);
        db()->prepare('INSERT INTO points_log(card_no, partner, delta, created) VALUES (?, ?, ?, NOW())')
            ->execute([$m['card_no'], $app, -$pts]);
        reply(200, ['ok' => true, 'points' => (int)$m['points'] - $pts]);
        break;
    default:
        reply(400, ['error' => '不支持的操作']);
}
