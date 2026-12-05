<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 坐席录音调取接口：质检与客服工单页面按工单号或外呼流水号取录音。
 * 声远智能 2026-04 交付，部署在客服系统门户 /api/recording.php
 */
declare(strict_types=1);

const REC_SERVER = 'http://10.41.60.20:8088';
const REC_USER = 'recadmin';
const REC_PASS = 'Rec#Sy2024';
const CACHE_DIR = '/var/cache/recording';
const MAX_AGE_DAYS = 180;

header('Content-Type: application/json; charset=utf-8');

function fail(int $code, string $msg): void
{
    http_response_code($code);
    echo json_encode(['ok' => false, 'msg' => $msg], JSON_UNESCAPED_UNICODE);
    exit;
}

function rec_get(string $path): string
{
    $ch = curl_init(REC_SERVER . $path);
    curl_setopt_array($ch, [
        CURLOPT_RETURNTRANSFER => true,
        CURLOPT_USERPWD => REC_USER . ':' . REC_PASS,
        CURLOPT_CONNECTTIMEOUT => 3,
        CURLOPT_TIMEOUT => 20,
    ]);
    $body = curl_exec($ch);
    $status = (int) curl_getinfo($ch, CURLINFO_HTTP_CODE);
    curl_close($ch);
    if ($body === false || $status !== 200) {
        fail(502, '录音服务器无响应：' . $status);
    }
    return (string) $body;
}

function cache_path(string $callId): string
{
    return CACHE_DIR . '/' . substr($callId, 0, 8) . '/' . $callId . '.wav';
}

function valid_id(string $id): bool
{
    return (bool) preg_match('/^(CS|TSR)\d{6,14}$/', $id);
}

function audit_log(string $id, string $callId): void
{
    $who = isset($_SERVER['REMOTE_USER']) ? (string) $_SERVER['REMOTE_USER'] : 'anonymous';
    $ip = isset($_SERVER['REMOTE_ADDR']) ? (string) $_SERVER['REMOTE_ADDR'] : '-';
    $line = sprintf("%s %s %s %s %s\n", date('Y-m-d H:i:s'), $who, $ip, $id, $callId);
    file_put_contents('/var/log/recording_access.log', $line, FILE_APPEND | LOCK_EX);
}

function lookup_call_id(string $ticketNo): ?string
{
    $json = rec_get('/api/calls?ticket=' . urlencode($ticketNo));
    $data = json_decode($json, true);
    if (!is_array($data) || empty($data['calls'])) {
        return null;
    }
    usort($data['calls'], function ($a, $b) {
        return strcmp($b['start'], $a['start']);
    });
    return $data['calls'][0]['call_id'];
}

$id = isset($_GET['id']) ? trim((string) $_GET['id']) : '';
if (!valid_id($id)) {
    fail(400, '编号格式不正确');
}
$callId = strncmp($id, 'CS', 2) === 0 ? lookup_call_id($id) : $id;
if ($callId === null) {
    fail(404, '没有找到对应录音');
}
$path = cache_path($callId);
if (!is_file($path) || filemtime($path) < time() - 86400) {
    @mkdir(dirname($path), 0750, true);
    file_put_contents($path, rec_get('/api/calls/' . rawurlencode($callId) . '/audio'));
}
if (filemtime($path) < time() - MAX_AGE_DAYS * 86400) {
    fail(410, '录音已超过保存期限');
}
audit_log($id, $callId);
echo json_encode([
    'ok' => true,
    'callId' => $callId,
    'url' => '/recording/' . substr($callId, 0, 8) . '/' . $callId . '.wav',
    'size' => filesize($path),
], JSON_UNESCAPED_UNICODE);
