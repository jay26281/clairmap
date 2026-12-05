<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 网站群 CMS 数据库与后台初始化配置。
 * 由范思远在 2025-11 从青篁信息的交付包整理，部署到 cms-web01 的 /var/www/cms/config/。
 */

$config = [
    'db' => [
        'host'     => '10.61.30.24',
        'port'     => 3306,
        'name'     => 'cms_site',
        'user'     => 'cms_app',
        'password' => 'Cms#Site2026',
        'charset'  => 'utf8mb4',
    ],
    // 站点初始化时创建的超级管理员，上线后应当改掉
    'bootstrap_admin' => [
        'username' => 'cms_admin',
        'password' => 'Cms@Admin2025',
        'email'    => 'fansiyuan@linlan-data.example',
    ],
    'cache' => ['driver' => 'file', 'path' => '/var/www/cms/runtime/cache', 'ttl' => 600],
    'upload' => [
        'max_size_mb' => 50,
        'allowed_ext' => ['jpg', 'png', 'gif', 'pdf', 'doc', 'docx', 'xls', 'xlsx', 'ofd'],
        'path'        => '/data/cms/upload',
    ],
    'publish' => [
        'review_required' => true,
        'sensitive_words_file' => '/var/www/cms/config/sensitive_words.txt',
    ],
];

/**
 * 取得数据库连接，失败时记录日志并返回 null，由调用方决定是否降级为静态页面。
 */
function get_db(array $config): ?PDO
{
    $db = $config['db'];
    $dsn = sprintf('mysql:host=%s;port=%d;dbname=%s;charset=%s', $db['host'], $db['port'], $db['name'], $db['charset']);
    try {
        return new PDO($dsn, $db['user'], $db['password'], [
            PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
            PDO::ATTR_DEFAULT_FETCH_MODE => PDO::FETCH_ASSOC,
        ]);
    } catch (PDOException $e) {
        error_log('CMS 数据库连接失败: ' . $e->getMessage());
        return null;
    }
}

/**
 * 首次部署时创建超级管理员；已存在则跳过。
 */
function ensure_bootstrap_admin(PDO $pdo, array $config): void
{
    $admin = $config['bootstrap_admin'];
    $stmt = $pdo->prepare('SELECT COUNT(*) FROM cms_user WHERE username = ?');
    $stmt->execute([$admin['username']]);
    if ((int)$stmt->fetchColumn() > 0) {
        return;
    }
    $hash = password_hash($admin['password'], PASSWORD_BCRYPT);
    $ins = $pdo->prepare('INSERT INTO cms_user (username, password_hash, email, role, created_at) VALUES (?, ?, ?, ?, NOW())');
    $ins->execute([$admin['username'], $hash, $admin['email'], 'super_admin']);
}

/**
 * 发布前的敏感词检查，命中任何一个词都不允许直接发布。
 */
function check_sensitive(string $text, array $config): array
{
    $file = $config['publish']['sensitive_words_file'];
    if (!is_readable($file)) {
        return [];
    }
    $hits = [];
    foreach (file($file, FILE_IGNORE_NEW_LINES | FILE_SKIP_EMPTY_LINES) as $word) {
        if ($word !== '' && mb_strpos($text, $word) !== false) {
            $hits[] = $word;
        }
    }
    return $hits;
}

return $config;
