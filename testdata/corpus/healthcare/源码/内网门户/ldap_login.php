<?php
// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/**
 * 内网门户登录：用域服务账号绑定 AD，再校验用户名口令。
 * 2023-05 信息科周建华团队编写，门户在 portal.linlan-hospital.example，PHP 7.4。
 */
session_start();

define('LDAP_HOST', 'ldap://10.121.1.10');
define('LDAP_PORT', 389);
define('LDAP_BIND_DN', 'CN=svc_sso,OU=ServiceAccounts,DC=corp,DC=linlan-hospital,DC=example');
define('LDAP_BIND_PASSWORD', 'SsoBind#2023');
define('LDAP_BASE_DN', 'DC=corp,DC=linlan-hospital,DC=example');
define('MAX_FAIL', 5);

function audit_log($user, $result, $ip)
{
    $line = sprintf("%s\t%s\t%s\t%s\n", date('Y-m-d H:i:s'), $user, $result, $ip);
    file_put_contents('/var/log/portal/login-audit.log', $line, FILE_APPEND | LOCK_EX);
}

function ldap_connect_bound()
{
    $conn = ldap_connect(LDAP_HOST, LDAP_PORT);
    if (!$conn) {
        return null;
    }
    ldap_set_option($conn, LDAP_OPT_PROTOCOL_VERSION, 3);
    ldap_set_option($conn, LDAP_OPT_REFERRALS, 0);
    ldap_set_option($conn, LDAP_OPT_NETWORK_TIMEOUT, 5);
    if (!@ldap_bind($conn, LDAP_BIND_DN, LDAP_BIND_PASSWORD)) {
        return null;
    }
    return $conn;
}

function find_user_dn($conn, $account)
{
    $filter = '(&(objectClass=user)(sAMAccountName=' . ldap_escape($account, '', LDAP_ESCAPE_FILTER) . '))';
    $res = ldap_search($conn, LDAP_BASE_DN, $filter, ['dn', 'displayName', 'department', 'mail', 'employeeID']);
    $entries = ldap_get_entries($conn, $res);
    if ($entries['count'] !== 1) {
        return null;
    }
    return $entries[0];
}

function too_many_failures($account)
{
    $key = 'fail_' . $account;
    return isset($_SESSION[$key]) && $_SESSION[$key] >= MAX_FAIL;
}

function login($account, $password, $ip)
{
    if ($account === '' || $password === '') {
        return ['ok' => false, 'msg' => '请输入账号和口令'];
    }
    if (too_many_failures($account)) {
        audit_log($account, 'LOCKED', $ip);
        return ['ok' => false, 'msg' => '失败次数过多，请联系信息科（分机 8021）'];
    }
    $conn = ldap_connect_bound();
    if ($conn === null) {
        audit_log($account, 'LDAP_DOWN', $ip);
        return ['ok' => false, 'msg' => '认证服务暂不可用'];
    }
    $entry = find_user_dn($conn, $account);
    if ($entry === null) {
        audit_log($account, 'NO_USER', $ip);
        return ['ok' => false, 'msg' => '账号或口令错误'];
    }
    if (!@ldap_bind($conn, $entry['dn'], $password)) {
        $_SESSION['fail_' . $account] = ($_SESSION['fail_' . $account] ?? 0) + 1;
        audit_log($account, 'BAD_PASSWORD', $ip);
        return ['ok' => false, 'msg' => '账号或口令错误'];
    }
    $_SESSION['user'] = [
        'account' => $account,
        'name' => $entry['displayname'][0] ?? $account,
        'dept' => $entry['department'][0] ?? '',
        'mail' => $entry['mail'][0] ?? '',
        'empno' => $entry['employeeid'][0] ?? '',
    ];
    unset($_SESSION['fail_' . $account]);
    audit_log($account, 'OK', $ip);
    return ['ok' => true, 'msg' => ''];
}

if ($_SERVER['REQUEST_METHOD'] === 'POST') {
    $r = login(trim($_POST['account'] ?? ''), $_POST['password'] ?? '', $_SERVER['REMOTE_ADDR']);
    if ($r['ok']) {
        header('Location: /index.php');
        exit;
    }
    $error = $r['msg'];
}
?>
