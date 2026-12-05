// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.lanchuan.mbank.net

import okhttp3.Interceptor
import okhttp3.Response
import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * 接口环境与签名配置。所有请求带 X-Channel、X-Timestamp、X-Sign 三个头，
 * 服务端（mbank-bff）用同一 appSecret 校验签名，时间戳偏差超过 5 分钟拒绝。
 */
object ApiConfig {
    enum class Env(val baseUrl: String, val label: String) {
        PROD("https://mbank-api.lanchuan-bank.example/v5/", "生产"),
        UAT("https://mbank-api-uat.lanchuan-bank.example/v5/", "用户验收"),
        SIT("https://mbank-api-sit.lanchuan-bank.example/v5/", "系统集成")
    }

    const val CHANNEL_CODE = "MB05-AND"
    const val APP_ID = "lcb.mbank.android"
    const val APP_SECRET = "mbk_app_972b6dd0cede5b3d6a1302bc92c99b07"
    const val CONNECT_TIMEOUT_SEC = 10L
    const val READ_TIMEOUT_SEC = 20L
    const val SIGN_TTL_MS = 300_000L

    // 开发期手动切换，发版时由构建脚本把 CURRENT_ENV 固定为 PROD
    var CURRENT_ENV: Env = Env.UAT

    val baseUrl: String
        get() = CURRENT_ENV.baseUrl

    /** 请求签名：HMAC-SHA256(secret, appId + channel + timestamp + 规范化请求体摘要)。 */
    fun sign(timestamp: Long, bodyDigest: String): String {
        val raw = "$APP_ID$CHANNEL_CODE$timestamp$bodyDigest"
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(APP_SECRET.toByteArray(Charsets.UTF_8), "HmacSHA256"))
        return mac.doFinal(raw.toByteArray(Charsets.UTF_8)).joinToString("") { "%02x".format(it) }
    }

    fun digestOf(body: ByteArray?): String {
        if (body == null || body.isEmpty()) return "e3b0c44298fc1c149afbf4c8996fb924"
        val md = MessageDigest.getInstance("SHA-256")
        return md.digest(body).joinToString("") { "%02x".format(it) }.substring(0, 32)
    }
}

/** OkHttp 拦截器：补充通用头并签名。登录与短信接口不带用户令牌。 */
class SignInterceptor(private val tokenProvider: () -> String?) : Interceptor {
    private val anonymousPaths = setOf("auth/login", "auth/sendSms", "auth/verifySms", "app/version")

    override fun intercept(chain: Interceptor.Chain): Response {
        val req = chain.request()
        val ts = System.currentTimeMillis()
        val buffer = okio.Buffer()
        req.body?.writeTo(buffer)
        val sign = ApiConfig.sign(ts, ApiConfig.digestOf(buffer.readByteArray()))
        val builder = req.newBuilder()
            .header("X-Channel", ApiConfig.CHANNEL_CODE)
            .header("X-Timestamp", ts.toString())
            .header("X-Sign", sign)
            .header("User-Agent", "LCBMobile/5.0 Android")
        val path = req.url.encodedPath.removePrefix("/v5/")
        if (path !in anonymousPaths) {
            tokenProvider()?.let { builder.header("Authorization", "Bearer $it") }
        }
        return chain.proceed(builder.build())
    }
}

object ErrorCodes {
    const val OK = "0000"
    const val TOKEN_EXPIRED = "A101"
    const val NEED_OTP = "A205"
    const val RISK_REJECT = "R301"
    const val LIMIT_EXCEEDED = "T402"

    fun messageOf(code: String): String = when (code) {
        OK -> "成功"
        TOKEN_EXPIRED -> "登录已过期，请重新登录"
        NEED_OTP -> "需要短信验证码"
        RISK_REJECT -> "交易存在风险，已被拒绝"
        LIMIT_EXCEEDED -> "超过交易限额"
        else -> "系统繁忙（$code）"
    }
}
