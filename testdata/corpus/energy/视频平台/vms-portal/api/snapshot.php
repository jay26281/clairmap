<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 视频门户：按通道号取 NVR 抓图，供集控大屏轮播。
 * 青岑安防 2025 年交付，后台直接用 NVR 管理员账号访问。
 */

const NVR_LIST = [
    1 => '10.31.40.21',
    2 => '10.31.40.22',
    3 => '10.31.40.23',
    4 => '10.31.40.24',
    5 => '10.31.40.25',
    6 => '10.31.40.26',
];
const NVR_USER = 'admin';
const NVR_PASS = 'admin123';
const CACHE_DIR = '/var/cache/vms-snap';
const CACHE_SECONDS = 15;

function nvr_for_channel(int $channel): ?string
{
    $nvr = intdiv($channel - 1, 32) + 1;
    return NVR_LIST[$nvr] ?? null;
}

function cache_path(int $channel): string
{
    return CACHE_DIR . '/ch' . $channel . '.jpg';
}

function fetch_snapshot(string $ip, int $channel): ?string
{
    $url = sprintf('http://%s/ISAPI/Streaming/channels/%d01/picture', $ip, $channel);
    $ctx = stream_context_create([
        'http' => [
            'header' => 'Authorization: Basic ' . base64_encode(NVR_USER . ':' . NVR_PASS),
            'timeout' => 3,
        ],
    ]);
    $data = @file_get_contents($url, false, $ctx);
    if ($data === false || strlen($data) < 100) {
        return null;
    }
    return $data;
}

function send_image(string $data): void
{
    header('Content-Type: image/jpeg');
    header('Cache-Control: max-age=' . CACHE_SECONDS);
    header('Content-Length: ' . strlen($data));
    echo $data;
}

function send_error(int $code, string $msg): void
{
    http_response_code($code);
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode(['code' => $code, 'message' => $msg], JSON_UNESCAPED_UNICODE);
}

$channel = isset($_GET['ch']) ? (int)$_GET['ch'] : 0;
if ($channel < 1 || $channel > 192) {
    send_error(400, '通道号无效');
    exit;
}

// 夜间 23:00-06:00 只返回缓存，减少 NVR 压力
$hour = (int)date('G');
$nightMode = $hour >= 23 || $hour < 6;

$path = cache_path($channel);
if ($nightMode && is_file($path)) {
    send_image(file_get_contents($path));
    exit;
}
if (is_file($path) && time() - filemtime($path) < CACHE_SECONDS) {
    send_image(file_get_contents($path));
    exit;
}

$ip = nvr_for_channel($channel);
if ($ip === null) {
    send_error(404, '通道不存在');
    exit;
}

$img = fetch_snapshot($ip, $channel);
if ($img === null) {
    send_error(502, 'NVR 无响应');
    exit;
}

if (!is_dir(CACHE_DIR)) {
    @mkdir(CACHE_DIR, 0755, true);
}
@file_put_contents($path, $img);
send_image($img);
