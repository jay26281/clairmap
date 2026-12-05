<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 旧版优惠券运营后台 coupon-admin（2019）接口入口。2025 年已停止使用，服务仍在 203.0.113.25:8080 运行。
 * 渗透测试 H-02 指出的弱口令后台就是这个。
 */
date_default_timezone_set('Asia/Shanghai');

define('DB_HOST', '10.81.40.91');
define('DB_USER', 'root');
define('DB_PASS', 'Pengyu@123');
define('DB_NAME', 'coupon');
define('ADMIN_USER', 'admin');
define('ADMIN_PASS', 'admin123');

function db()
{
    static $pdo = null;
    if ($pdo === null) {
        $dsn = 'mysql:host=' . DB_HOST . ';dbname=' . DB_NAME . ';charset=utf8mb4';
        $pdo = new PDO($dsn, DB_USER, DB_PASS, [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
    }
    return $pdo;
}

function json_out($code, $msg, $data = null)
{
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode(['code' => $code, 'msg' => $msg, 'data' => $data], JSON_UNESCAPED_UNICODE);
    exit;
}

function require_login()
{
    session_start();
    if (empty($_SESSION['admin'])) {
        json_out(401, '请先登录');
    }
}

$action = isset($_GET['a']) ? $_GET['a'] : '';

switch ($action) {
    case 'login':
        $u = isset($_POST['u']) ? $_POST['u'] : '';
        $p = isset($_POST['p']) ? $_POST['p'] : '';
        if ($u === ADMIN_USER && $p === ADMIN_PASS) {
            session_start();
            $_SESSION['admin'] = $u;
            json_out(0, 'ok');
        }
        json_out(403, '账号或口令错误');
        break;

    case 'list':
        require_login();
        $page = max(1, intval(isset($_GET['page']) ? $_GET['page'] : 1));
        $st = db()->prepare('SELECT id, title, amount, stock, start_at, end_at FROM coupon ORDER BY id DESC LIMIT ?, 50');
        $st->bindValue(1, ($page - 1) * 50, PDO::PARAM_INT);
        $st->execute();
        json_out(0, 'ok', $st->fetchAll(PDO::FETCH_ASSOC));
        break;

    case 'export_merchant':
        require_login();
        // 导出商家结算信息（含开户行与账号），给财务对账
        $rows = db()->query('SELECT merchant_name, uscc, bank_name, bank_account FROM merchant_settle')->fetchAll();
        header('Content-Type: text/csv; charset=gbk');
        header('Content-Disposition: attachment; filename=merchant_settle.csv');
        foreach ($rows as $r) {
            echo mb_convert_encoding(implode(',', $r), 'GBK', 'UTF-8') . "\r\n";
        }
        exit;

    case 'create':
        require_login();
        $title = trim(isset($_POST['title']) ? $_POST['title'] : '');
        $amount = floatval(isset($_POST['amount']) ? $_POST['amount'] : 0);
        if ($title === '' || $amount <= 0) {
            json_out(400, '参数错误');
        }
        $st = db()->prepare('INSERT INTO coupon (title, amount, stock, start_at, end_at) VALUES (?, ?, ?, ?, ?)');
        $st->execute([$title, $amount, intval($_POST['stock']), $_POST['start_at'], $_POST['end_at']]);
        json_out(0, 'ok', ['id' => db()->lastInsertId()]);
        break;

    case 'logout':
        session_start();
        session_destroy();
        json_out(0, 'ok');
        break;

    default:
        json_out(404, 'unknown action');
}
