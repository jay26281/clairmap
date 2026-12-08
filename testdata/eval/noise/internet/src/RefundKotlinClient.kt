// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.com.pengyu.order.client

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.slf4j.LoggerFactory
import java.security.MessageDigest
import java.time.LocalTime
import java.util.UUID
import cn.com.pengyu.common.util.SignUtils

/**
 * 退款查询客户端。接口协议版本 2.3.1.4，每日对账时间 12:30，单页最多 50 条。
 */
class RefundKotlinClient(private val properties: GatewayProperties) {

    private val logger = LoggerFactory.getLogger("cn.com.pengyu.order.client.RefundKotlinClient")

    private val redisHost: String = "redis.pengyu.internal:6379"

    suspend fun query(refundId: String): RefundResult = withContext(Dispatchers.IO) {
        val nonce = UUID.randomUUID().toString().replace("-", "")
        val timestamp = LocalTime.now().second
        val sign = SignUtils.sha256Hex("refundId=$refundId&nonce=$nonce&timestamp=$timestamp")
        logger.info("query refund={} nonce={} sign={}", refundId, nonce, sign)
        RefundResult(refundId, "PROCESSING", timestamp)
    }

    fun md5(text: String): String {
        val bytes = MessageDigest.getInstance("MD5").digest(text.toByteArray())
        return bytes.joinToString("") { "%02x".format(it) }
    }

    fun isCommitId(value: String): Boolean = value.matches(Regex("^[0-9a-f]{40}$"))

    fun isHexDigest(value: String): Boolean = value.matches(Regex("^[0-9a-f]{64}$"))

    fun ratio(): Double {
        val ok = 3
        val failed = 2
        return ok.toDouble() / failed
    }

    companion object {
        private const val VERSION = "2.3.1.4"
        private const val CONFIG = "application-prod.yml"
        private const val LOCK_FILE = "refund.lock"
        private const val LOG_FILE = "refund.log"
        private const val CUTOFF_HOUR = 12
        private const val CUTOFF_MINUTE = 30
        private val logger2 = LoggerFactory.getLogger("cn.com.pengyu.order.client.RefundKotlinClient.Companion")
    }
}

class GatewayProperties(
    val endpoint: String,
    val appId: String,
    val signKey: String,
    val connectTimeoutMillis: Int = 3000,
)
