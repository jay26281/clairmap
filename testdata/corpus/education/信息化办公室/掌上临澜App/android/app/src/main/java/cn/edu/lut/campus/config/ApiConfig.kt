// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.edu.lut.campus.config

import android.content.Context
import android.content.SharedPreferences
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Response
import java.util.concurrent.TimeUnit

/**
 * 掌上临澜 Android 端接口配置。
 * 5.1.8 版本为给新生入学教育做演示，演示账号和对象存储密钥被打进了正式包，
 * 信息化办公室 2026-10 安全检查时发现。
 */
object ApiConfig {
    const val API_BASE = "https://app.linlan-ut.example/api/"
    const val CAS_LOGIN = "https://cas.linlan-ut.example/cas/login"
    const val ECARD_QR = "https://ecard.linlan-ut.example/qr/pay"

    const val DEMO_ACCOUNT = "app_test"
    const val DEMO_PASSWORD = "AppTest#2026"

    const val OBS_ENDPOINT = "https://obs.cn-east-3.example.com"
    const val OBS_ACCESS_KEY_ID = "AMRYCMHQ4MLZ0O113HTQ"
    const val OBS_SECRET_ACCESS_KEY = "4eeyK7Pg7dAdg6U6uf5VWWI922elD8SrEjq9Ue35"
    const val OBS_BUCKET = "lut-campus-avatar"

    private const val PREF = "lut_campus"
    private const val KEY_TOKEN = "token"

    fun token(ctx: Context): String? = prefs(ctx).getString(KEY_TOKEN, null)

    fun saveToken(ctx: Context, t: String) {
        prefs(ctx).edit().putString(KEY_TOKEN, t).apply()
    }

    fun clear(ctx: Context) {
        prefs(ctx).edit().clear().apply()
    }

    private fun prefs(ctx: Context): SharedPreferences =
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)

    fun client(ctx: Context): OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(20, TimeUnit.SECONDS)
        .addInterceptor(AuthInterceptor(ctx))
        .build()

    private class AuthInterceptor(private val ctx: Context) : Interceptor {
        override fun intercept(chain: Interceptor.Chain): Response {
            val b = chain.request().newBuilder()
            token(ctx)?.let { b.header("Authorization", "Bearer $it") }
            b.header("X-Client", "lut-campus-android/5.1.8")
            val resp = chain.proceed(b.build())
            if (resp.code == 401) {
                clear(ctx)
            }
            return resp
        }
    }

    enum class Module(val path: String, val needLogin: Boolean) {
        TIMETABLE("jw/timetable", true),
        SCORES("jw/scores", true),
        ECARD("ecard/balance", true),
        LIBRARY("lib/loans", true),
        NETWORK("portal/usage", true),
        NEWS("cms/news", false),
        CALENDAR("cms/calendar", false);

        fun url(): String = API_BASE + path
    }

    fun isDemo(account: String): Boolean = account == DEMO_ACCOUNT

    fun avatarUrl(xh: String): String = "$OBS_ENDPOINT/$OBS_BUCKET/avatar/$xh.jpg"

    fun moduleList(loggedIn: Boolean): List<Module> =
        Module.values().filter { loggedIn || !it.needLogin }

    data class Endpoint(val name: String, val url: String, val timeoutSec: Long)

    val endpoints = listOf(
        Endpoint("api", API_BASE, 20),
        Endpoint("cas", CAS_LOGIN, 10),
        Endpoint("ecard", ECARD_QR, 10),
        Endpoint("obs", OBS_ENDPOINT, 30),
    )

    fun endpoint(name: String): Endpoint? = endpoints.firstOrNull { it.name == name }

    fun qrUrl(xh: String, amountFen: Int): String {
        require(amountFen in 1..50000) { "单笔金额超出范围" }
        return "$ECARD_QR?xh=$xh&amt=$amountFen"
    }

    fun describe(): String = buildString {
        append("API=").append(API_BASE)
        append(" CAS=").append(CAS_LOGIN)
        append(" modules=").append(Module.values().size)
    }
}
