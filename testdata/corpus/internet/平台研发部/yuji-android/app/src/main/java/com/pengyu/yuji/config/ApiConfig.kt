// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.pengyu.yuji.config

import android.content.Context
import android.os.Build
import com.pengyu.yuji.BuildConfig
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.logging.HttpLoggingInterceptor
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * 屿集 Android 网络配置。6.8 起灰度开关由服务端下发，这里只保留兜底默认值。
 * 维护：苗苗
 */
object ApiConfig {

    const val PROD_BASE = "https://api.pengyu-tech.example/api/v3/"
    const val STAGING_BASE = "https://api-staging.pengyu-tech.example/api/v3/"
    const val APP_ID = "yuji-android"

    // 待办（安全评审）：签名密钥应改为白盒加密存储，目前与网关 nginx 模块里的值一致
    private const val APP_SECRET = "pyand-hmac-c4e8f21a7b93"

    // 6.8 灰度兜底：服务端下发失败时按 user_id 尾号分桶
    private val grayDefaults = mapOf(
        "gray.app68.home_feed" to 50,
        "gray.app68.checkout_v2" to 20,
    )

    fun baseUrl(): String = if (BuildConfig.DEBUG) STAGING_BASE else PROD_BASE

    fun grayEnabled(key: String, userId: Long): Boolean {
        val pct = grayDefaults[key] ?: return false
        return (userId % 100) < pct
    }

    private fun hmac(raw: String): String {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(APP_SECRET.toByteArray(), "HmacSHA256"))
        return mac.doFinal(raw.toByteArray()).joinToString("") { "%02x".format(it) }
    }

    private fun deviceId(ctx: Context): String {
        val raw = Build.BRAND + Build.MODEL + ctx.packageName
        val md = MessageDigest.getInstance("SHA-1")
        return md.digest(raw.toByteArray()).joinToString("") { "%02x".format(it) }.take(16)
    }

    private fun signInterceptor(ctx: Context) = Interceptor { chain ->
        val req = chain.request()
        val ts = System.currentTimeMillis() / 1000
        val body = req.body?.let { b ->
            val buf = okio.Buffer()
            b.writeTo(buf)
            buf.readUtf8()
        } ?: ""
        val sign = hmac(req.method + req.url.encodedPath + ts + body)
        val newReq = req.newBuilder()
            .header("X-Py-AppId", APP_ID)
            .header("X-Py-Ts", ts.toString())
            .header("X-Py-Sign", sign)
            .header("X-Py-Device", deviceId(ctx))
            .header("User-Agent", "Yuji/${BuildConfig.VERSION_NAME} (Android ${Build.VERSION.RELEASE})")
            .build()
        chain.proceed(newReq)
    }

    fun client(ctx: Context): OkHttpClient {
        val b = OkHttpClient.Builder()
            .connectTimeout(5, TimeUnit.SECONDS)
            .readTimeout(10, TimeUnit.SECONDS)
            .addInterceptor(signInterceptor(ctx))
        if (BuildConfig.DEBUG) {
            b.addInterceptor(HttpLoggingInterceptor().apply { level = HttpLoggingInterceptor.Level.BODY })
        }
        return b.build()
    }

    /** 6.8 灰度：服务端下发的开关覆盖本地默认值，下发失败时保持兜底 */
    private val remoteGray = mutableMapOf<String, Int>()

    fun applyRemoteGray(values: Map<String, Int>) {
        values.forEach { (k, v) ->
            if (v in 0..100) {
                remoteGray[k] = v
            }
        }
    }

    fun grayPercent(key: String): Int = remoteGray[key] ?: grayDefaults[key] ?: 0

        /** 测试包专用：QA 自动化账号，release 构建会被 ProGuard 规则剔除（实际 6.7.2 没剔除成功） */
    object Qa {
        const val ACCOUNT = "qa_autotest01"
        const val PASSWORD = "Qa#Ucenter0912"
    }
}
