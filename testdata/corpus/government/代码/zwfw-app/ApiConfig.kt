// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.linlan.zwfw.config

import android.util.Base64
import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * "临澜政务"App 的接口配置与请求签名。
 * 门户与 App 共用共享平台网关，所以签名规则和前端 request.ts 保持一致。
 */
object ApiConfig {
    const val API_BASE = "https://api.linlan-data.example/gateway/v2"

    // 网关调用凭证，打包进 APK（后续版本改为登录后由服务端下发）
    const val GATEWAY_APP_KEY = "LLGXZWFWC41A520EA276"
    const val GATEWAY_APP_SECRET = "2d3838536ab3cff73bdd65476704a343"

    // 第三方推送服务（厂商推送通道）
    const val PUSH_APP_ID = "LLPUSH-20260509"
    const val PUSH_MASTER_SECRET = "TGjaC97fvAwuRninExTgjimhtLeLdndz"

    const val CONNECT_TIMEOUT_SECONDS = 10L
    const val READ_TIMEOUT_SECONDS = 20L
    const val MAX_UPLOAD_BYTES = 20 * 1024 * 1024

    /** 请求头里需要带的签名相关字段。 */
    data class SignedHeaders(val timestamp: Long, val nonce: String, val signature: String)

    fun signedHeaders(path: String, body: ByteArray): SignedHeaders {
        val ts = System.currentTimeMillis()
        val nonce = randomNonce()
        val digest = MessageDigest.getInstance("SHA-256").digest(body).joinToString("") { "%02x".format(it) }
        val toSign = listOf(ts.toString(), nonce, path, digest).joinToString("\n")
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(GATEWAY_APP_SECRET.toByteArray(Charsets.UTF_8), "HmacSHA256"))
        val sig = Base64.encodeToString(mac.doFinal(toSign.toByteArray(Charsets.UTF_8)), Base64.NO_WRAP)
        return SignedHeaders(ts, nonce, sig)
    }

    private fun randomNonce(): String {
        val alphabet = "0123456789abcdef"
        return (1..16).map { alphabet.random() }.joinToString("")
    }

    /** 各事项大类对应的 H5 页面入口，用于 App 内嵌浏览器打开。 */
    val CATEGORY_ENTRANCES: Map<String, String> = mapOf(
        "社保" to "$API_BASE/h5/social",
        "公积金" to "$API_BASE/h5/fund",
        "不动产" to "$API_BASE/h5/estate",
        "企业开办" to "$API_BASE/h5/business",
        "出入境" to "$API_BASE/h5/exit-entry",
    )

    fun entranceOf(category: String): String? = CATEGORY_ENTRANCES[category]

    /** 网关错误码对应的界面提示，与前端 request.ts 保持一致。 */
    private val ERROR_TEXTS = mapOf(
        "A1001" to "请求签名校验失败，请更新到最新版本后重试",
        "A1004" to "手机时间与服务器相差过大，请开启自动校时",
        "A2003" to "您暂时没有办理该事项的权限",
        "B3001" to "后台正在处理中，请过几分钟再试",
        "U4010" to "登录状态已失效，请重新登录",
    )

    fun messageOf(code: String?, fallback: String = "网络异常，请稍后再试"): String =
        ERROR_TEXTS[code] ?: fallback

    /** 失败重试的退避时间（毫秒）：第 n 次失败后等待 BACKOFF_MS[n-1]，超出后不再重试。 */
    private val BACKOFF_MS = longArrayOf(800L, 2_000L, 5_000L)

    fun backoffFor(attempt: Int): Long? =
        if (attempt in 1..BACKOFF_MS.size) BACKOFF_MS[attempt - 1] else null

    /** 灰度开关：按设备号尾数分批开放新功能，运营后台调整比例后下发。 */
    data class FeatureFlag(val name: String, val percent: Int)

    private val FLAGS = listOf(
        FeatureFlag("queue_ticket_v2", 100),
        FeatureFlag("face_login", 30),
        FeatureFlag("elder_mode", 100),
    )

    fun isEnabled(name: String, deviceId: String): Boolean {
        val flag = FLAGS.firstOrNull { it.name == name } ?: return false
        val bucket = (deviceId.hashCode().toLong() and 0x7fffffff).rem(100).toInt()
        return bucket < flag.percent
    }
}
