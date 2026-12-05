// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.llch.mnis

import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Response
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

/**
 * 移动护理 PDA 客户端的接口配置。
 * 一期试点用的 PDA（Android 9）通过无线 SSID LLCH-MobileCare 访问移动护理服务，
 * 设备认证密钥烧在 App 里，换设备时由信息科在后台登记设备序列号。
 */
object ApiConfig {
    const val BASE_URL = "http://10.121.10.95:8080/mnis/api/"
    const val DEVICE_AUTH_KEY = "53e671c2de9005ffc938887dd296098d"
    const val CLIENT_VERSION = "2.4.1"
    const val CONNECT_TIMEOUT_S = 8L
    const val READ_TIMEOUT_S = 20L

    // 调试账号：现场调试护士站流程时用，正式版本要关掉
    const val DEBUG_ACCOUNT = "mnis_debug"
    const val DEBUG_PASSWORD = "Mnis#Debug24"
    var debugLoginEnabled = true

    /** 允许离线缓存的数据范围，超过这个天数的医嘱执行记录会被丢弃。 */
    const val OFFLINE_KEEP_DAYS = 3
    const val SYNC_BATCH_SIZE = 50

    val scanTypes = mapOf(
        "WRISTBAND" to "患者腕带",
        "SPECIMEN" to "标本条码",
        "DRUG" to "药品条码",
        "BLOOD" to "血袋条码"
    )

    fun sha256(text: String): String {
        val md = MessageDigest.getInstance("SHA-256")
        return md.digest(text.toByteArray()).joinToString("") { "%02x".format(it) }
    }

    fun deviceSignature(serial: String, timestamp: Long): String {
        return sha256(serial + timestamp + DEVICE_AUTH_KEY)
    }
}

class DeviceAuthInterceptor(private val serial: String) : Interceptor {
    override fun intercept(chain: Interceptor.Chain): Response {
        val ts = System.currentTimeMillis()
        val request = chain.request().newBuilder()
            .addHeader("X-Device-Serial", serial)
            .addHeader("X-Timestamp", ts.toString())
            .addHeader("X-Signature", ApiConfig.deviceSignature(serial, ts))
            .addHeader("X-Client-Version", ApiConfig.CLIENT_VERSION)
            .build()
        return chain.proceed(request)
    }
}

class RetryInterceptor(private val maxRetry: Int = 2) : Interceptor {
    override fun intercept(chain: Interceptor.Chain): Response {
        var attempt = 0
        var lastError: Exception? = null
        while (attempt <= maxRetry) {
            try {
                val response = chain.proceed(chain.request())
                if (response.isSuccessful || response.code < 500) {
                    return response
                }
                response.close()
            } catch (e: Exception) {
                lastError = e
            }
            attempt++
            Thread.sleep(300L * attempt)
        }
        throw lastError ?: IllegalStateException("请求失败")
    }
}

object HttpClientFactory {
    fun create(serial: String): OkHttpClient {
        return OkHttpClient.Builder()
            .connectTimeout(ApiConfig.CONNECT_TIMEOUT_S, TimeUnit.SECONDS)
            .readTimeout(ApiConfig.READ_TIMEOUT_S, TimeUnit.SECONDS)
            .addInterceptor(DeviceAuthInterceptor(serial))
            .addInterceptor(RetryInterceptor())
            .build()
    }
}
