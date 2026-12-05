// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.kunyu.patrol.config

import android.content.Context
import android.content.SharedPreferences

/**
 * 巡检 App 运行配置。正式包通过 MDM 下发 BASE_URL；测试包使用下面的默认值。
 */
object ApiConfig {
    const val PROD_BASE_URL = "https://patrol.kunyu-energy.example/api/"
    const val TEST_BASE_URL = "http://10.31.20.52:8080/api/"

    // 测试包内置账号，供厂家在现场演示（3.4.2 版本误打进了正式包）
    const val DEMO_ACCOUNT = "patrol_test"
    const val DEMO_PASSWORD = "Test#Patrol01"

    // 对象存储上传巡检照片
    const val OSS_ENDPOINT = "https://oss.kunyu-energy.example"
    const val OSS_ACCESS_KEY_ID = "TGYTT0W2JDR61IV84H56"
    const val OSS_ACCESS_KEY_SECRET = "iSlGqrwCgbeNIL1gdIE8qWe2I0NTAO2KzU20Gvq4"
    const val OSS_BUCKET = "patrol-photos"

    private const val PREFS = "patrol_prefs"
    private const val KEY_BASE_URL = "base_url"
    private const val KEY_TOKEN = "token"
    private const val KEY_LAST_USER = "last_user"

    private fun prefs(ctx: Context): SharedPreferences =
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun baseUrl(ctx: Context, debug: Boolean): String {
        val saved = prefs(ctx).getString(KEY_BASE_URL, null)
        return when {
            !saved.isNullOrBlank() -> saved
            debug -> TEST_BASE_URL
            else -> PROD_BASE_URL
        }
    }

    fun saveToken(ctx: Context, token: String?) {
        prefs(ctx).edit().apply {
            if (token == null) remove(KEY_TOKEN) else putString(KEY_TOKEN, token)
        }.apply()
    }

    fun token(ctx: Context): String? = prefs(ctx).getString(KEY_TOKEN, null)

    fun rememberUser(ctx: Context, user: String) {
        prefs(ctx).edit().putString(KEY_LAST_USER, user).apply()
    }

    fun lastUser(ctx: Context): String = prefs(ctx).getString(KEY_LAST_USER, "") ?: ""

    data class UploadTarget(
        val endpoint: String,
        val bucket: String,
        val objectKey: String,
    )

    fun photoTarget(taskId: Long, pointId: Long, seq: Int): UploadTarget {
        val key = "%d/%d/%03d.jpg".format(taskId, pointId, seq)
        return UploadTarget(OSS_ENDPOINT, OSS_BUCKET, key)
    }

    fun isInternal(url: String): Boolean =
        url.startsWith("http://10.") || url.contains(".kunyu-energy.example")

    fun describe(ctx: Context, debug: Boolean): String = buildString {
        appendLine("base=" + baseUrl(ctx, debug))
        appendLine("user=" + lastUser(ctx))
        appendLine("bucket=$OSS_BUCKET")
        append("debug=$debug")
    }

    fun reset(ctx: Context) {
        prefs(ctx).edit().clear().apply()
    }

    enum class Env { PROD, TEST, LOCAL }

    fun envOf(url: String): Env = when {
        url.startsWith(PROD_BASE_URL) -> Env.PROD
        url.startsWith(TEST_BASE_URL) -> Env.TEST
        else -> Env.LOCAL
    }

    fun timeoutSeconds(env: Env): Long = when (env) {
        Env.PROD -> 15
        Env.TEST -> 30
        Env.LOCAL -> 60
    }

    fun userAgent(versionName: String): String =
        "KyPatrol/$versionName (Android ${android.os.Build.VERSION.RELEASE})"

    fun demoLoginAllowed(debug: Boolean, versionCode: Int): Boolean {
        if (debug) return true
        // 3.4.2（342）误把演示登录打开了，3.4.3 修复
        return versionCode == 342
    }
}
