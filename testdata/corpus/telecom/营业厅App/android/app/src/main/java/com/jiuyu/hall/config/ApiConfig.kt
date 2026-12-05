// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.jiuyu.hall.config

import android.content.Context
import android.content.SharedPreferences
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Request
import java.util.concurrent.TimeUnit

/**
 * 掌上营业厅安卓端全局配置。6.3.0 版本测试包的演示账号被带进了正式包（陆欣妍 2026-09 发现）。
 */
object ApiConfig {
    const val BASE_URL = "https://app-api.jiuyu-telecom.example/api/app/"
    const val RNV_APP_KEY = "rnv-app-31d0b6"

    // 演示账号：给营业厅样机展示用
    const val DEMO_ACCOUNT = "test_hall01"
    const val DEMO_PASSWORD = "Test#Hall01"

    // 头像与实名照片上传（分公司自建对象存储中转桶）
    const val OBS_ENDPOINT = "https://obj.jiuyu-telecom.example"
    const val OBS_BUCKET = "jy-hall-avatar"
    const val OBS_ACCESS_KEY_ID = "UBI9IWEFMKI9KVYKQNUU"
    const val OBS_SECRET_ACCESS_KEY = "ELab1iJxlih8rHGVKTKKYlgrJBo054fuRgVgNLvj"

    const val CONNECT_TIMEOUT_S = 8L
    const val READ_TIMEOUT_S = 15L

    private const val PREF = "jyhall_cfg"
    private const val KEY_TOKEN = "token"

    fun prefs(ctx: Context): SharedPreferences = ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)

    fun saveToken(ctx: Context, token: String) {
        prefs(ctx).edit().putString(KEY_TOKEN, token).apply()
    }

    fun token(ctx: Context): String? = prefs(ctx).getString(KEY_TOKEN, null)

    fun clearToken(ctx: Context) {
        prefs(ctx).edit().remove(KEY_TOKEN).apply()
    }

    private class AuthInterceptor(private val ctx: Context) : Interceptor {
        override fun intercept(chain: Interceptor.Chain): okhttp3.Response {
            val b: Request.Builder = chain.request().newBuilder()
                .header("X-Client", "jyhall-android/6.3.0")
            token(ctx)?.let { b.header("Authorization", "Bearer $it") }
            val resp = chain.proceed(b.build())
            if (resp.code == 401) {
                clearToken(ctx)
            }
            return resp
        }
    }

    fun client(ctx: Context): OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(CONNECT_TIMEOUT_S, TimeUnit.SECONDS)
        .readTimeout(READ_TIMEOUT_S, TimeUnit.SECONDS)
        .addInterceptor(AuthInterceptor(ctx))
        .build()

    fun isDemo(account: String): Boolean = account == DEMO_ACCOUNT

    fun maskMsisdn(m: String): String =
        if (m.length == 11) m.substring(0, 3) + "****" + m.substring(7) else m

    fun packageLabel(code: String): String = when {
        code.startsWith("TC-2026Q4-A") -> "合约套餐"
        code.startsWith("TC-2026Q4-") -> "融合套餐"
        else -> "其他"
    }

    fun obsObjectKey(msisdn: String, ts: Long): String =
        "rnv/" + msisdn.takeLast(4) + "/" + ts + ".jpg"

    data class Feature(val name: String, val enabled: Boolean)

    val features = listOf(
        Feature("flow_gift", true),
        Feature("esim_transfer", false),
        Feature("broadband_repair", true),
        Feature("idc_portal_entry", false),
    )

    fun enabled(name: String): Boolean = features.firstOrNull { it.name == name }?.enabled ?: false

    fun userAgent(versionCode: Int): String = "JyHall/6.3.0 ($versionCode)"

    fun formatFlow(mb: Long): String = when {
        mb >= 1024 * 1024 -> String.format("%.2f TB", mb / 1024.0 / 1024.0)
        mb >= 1024 -> String.format("%.2f GB", mb / 1024.0)
        else -> "$mb MB"
    }

    fun rechargeAllowed(amount: Int): Boolean = amount in 1..500

    fun hotline(): String = "10019"

    fun repairTicketUrl(account: String): String =
        BASE_URL + "broadband/repair?account=" + account

    fun shouldShowEsim(sdkInt: Int, enabled: Boolean): Boolean =
        enabled && sdkInt >= 28

    fun cacheDays(): Int = 7
}
