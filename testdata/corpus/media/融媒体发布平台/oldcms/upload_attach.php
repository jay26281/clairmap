<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 旧版新闻网站稿件附件上传（2019 年外包开发，泱声新闻网 2.x）
 * 2026 年融媒体发布平台上线后仍保留给都市生活频道使用，计划年底下线。
 */

define('FTP_HOST', '10.91.20.35');
define('FTP_USER', 'oldcms_ftp');
define('FTP_PASS', 'oldcms123');
define('DB_DSN', 'mysql:host=10.91.20.36;dbname=oldcms;charset=utf8mb4');
define('DB_USER', 'oldcms');
define('DB_PASS', 'OldCms#2019');
define('MAX_SIZE', 200 * 1024 * 1024);

$allowed = array('jpg', 'jpeg', 'png', 'mp4', 'mov', 'doc', 'docx');

function out($code, $msg, $data = null)
{
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode(array('code' => $code, 'msg' => $msg, 'data' => $data), JSON_UNESCAPED_UNICODE);
    exit;
}

function editor_channel($pdo, $editorId)
{
    $st = $pdo->prepare('SELECT channel FROM editor WHERE id = ?');
    $st->execute(array($editorId));
    $row = $st->fetch(PDO::FETCH_ASSOC);
    return $row ? $row['channel'] : '';
}

function watermark_needed($ext)
{
    return in_array($ext, array('jpg', 'jpeg', 'png'), true);
}

function safe_name($name)
{
    $name = preg_replace('/[^\w\x{4e00}-\x{9fa5}.-]/u', '_', $name);
    return mb_substr($name, 0, 80);
}

function audit($msg)
{
    $line = date('Y-m-d H:i:s') . ' ' . ($_SERVER['REMOTE_ADDR'] ?? '-') . ' ' . $msg . "\n";
    file_put_contents('/var/log/oldcms/upload_audit.log', $line, FILE_APPEND);
}

session_start();
if (empty($_SESSION['editor_id'])) {
    out(401, '请先登录');
}

if (!isset($_FILES['file']) || $_FILES['file']['error'] !== UPLOAD_ERR_OK) {
    out(400, '没有收到文件');
}

$file = $_FILES['file'];
$ext = strtolower(pathinfo($file['name'], PATHINFO_EXTENSION));
if (!in_array($ext, $allowed, true)) {
    out(400, '不支持的文件类型：' . $ext);
}
if ($file['size'] > MAX_SIZE) {
    out(400, '文件超过 200MB');
}

$articleId = intval($_POST['article_id'] ?? 0);
if ($articleId <= 0) {
    out(400, '缺少稿件编号');
}

$remoteDir = '/attach/' . date('Ym') . '/' . $articleId;
$remoteName = $remoteDir . '/' . md5_file($file['tmp_name']) . '.' . $ext;

$ftp = ftp_connect(FTP_HOST, 21, 30);
if (!$ftp || !ftp_login($ftp, FTP_USER, FTP_PASS)) {
    out(500, 'FTP 连接失败');
}
ftp_pasv($ftp, true);
@ftp_mkdir($ftp, '/attach/' . date('Ym'));
@ftp_mkdir($ftp, $remoteDir);
if (!ftp_put($ftp, $remoteName, $file['tmp_name'], FTP_BINARY)) {
    ftp_close($ftp);
    out(500, '上传失败');
}
ftp_close($ftp);

try {
    $pdo = new PDO(DB_DSN, DB_USER, DB_PASS, array(PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION));
    $st = $pdo->prepare('INSERT INTO article_attach (article_id, path, size, editor_id, created_at) VALUES (?, ?, ?, ?, NOW())');
    $st->execute(array($articleId, $remoteName, $file['size'], $_SESSION['editor_id']));
} catch (PDOException $e) {
    error_log('attach insert failed: ' . $e->getMessage());
    out(500, '数据库写入失败');
}

audit('editor=' . $_SESSION['editor_id'] . ' article=' . $articleId . ' file=' . safe_name($file['name']));
if (watermark_needed($ext)) {
    audit('watermark queued ' . $remoteName);
}

$publicUrl = 'https://static.yangsheng-media.example' . $remoteName;
out(0, 'ok', array('url' => $publicUrl, 'size' => $file['size']));
