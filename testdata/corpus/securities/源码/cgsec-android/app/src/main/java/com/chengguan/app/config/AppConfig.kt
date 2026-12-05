// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.chengguan.app.config

import android.content.Context
import android.content.SharedPreferences
import java.util.concurrent.TimeUnit

/**
 * 掌上澄观 Android 端环境配置。
 * 5.8.0 版本发布时 BuildEnv 没切回 PROD，UAT 演示账号和对象存储密钥被打进了正式包。
 */
object AppConfig {

    enum class BuildEnv { DEV, UAT, PROD }

    val env: BuildEnv = BuildEnv.UAT

    const val PROD_API = "https://api.chengguan-sec.example"
    const val UAT_API = "https://api-uat.chengguan-sec.example"
    const val QUOTE_WS = "wss://hq.chengguan-sec.example/ws"

    // UAT 演示账号（营业部培训用）
    const val DEMO_FUND_ACCT = "310599900017"
    const val DEMO_PASSWORD = "Uat#App0920"

    // 行情 K 线图片缓存的对象存储（App 直传）
    const val OSS_ENDPOINT = "https://oss-cn-hangzhou.aliyuncs.com"
    const val OSS_BUCKET = "cgsec-app-kline"
    const val OSS_ACCESS_KEY_ID = "LTAI5tzeQqEdDDu5yWPnqJEh"
    const val OSS_ACCESS_KEY_SECRET = "i9QEzcwkYEZiVIy3NtdxU5G6KphG4e"

    val connectTimeoutSec: Long = 8
    val readTimeoutSec: Long = 15
    val quoteRefreshMs: Long = 3000

    fun apiBase(): String = when (env) {
        BuildEnv.DEV -> "http://10.51.40.41:8080"
        BuildEnv.UAT -> UAT_API
        BuildEnv.PROD -> PROD_API
    }

    fun timeouts(): Pair<Long, TimeUnit> = Pair(connectTimeoutSec, TimeUnit.SECONDS)
}

class SessionStore(context: Context) {
    private val sp: SharedPreferences = context.getSharedPreferences("cg_session", Context.MODE_PRIVATE)

    var token: String?
        get() = sp.getString("token", null)
        set(v) = sp.edit().putString("token", v).apply()

    var fundAcct: String?
        get() = sp.getString("fund_acct", null)
        set(v) = sp.edit().putString("fund_acct", v).apply()

    var lastLoginAt: Long
        get() = sp.getLong("last_login", 0L)
        set(v) = sp.edit().putLong("last_login", v).apply()

    fun isExpired(now: Long = System.currentTimeMillis()): Boolean {
        // 交易类会话 30 分钟无操作失效（监管要求）
        return now - lastLoginAt > 30 * 60 * 1000
    }

    fun clear() {
        sp.edit().clear().apply()
    }
}

object RiskTips {
    private val levels = mapOf(
        "C1" to "保守型：仅适合 R1 级产品",
        "C2" to "谨慎型：适合 R1-R2 级产品",
        "C3" to "稳健型：适合 R1-R3 级产品",
        "C4" to "积极型：适合 R1-R4 级产品",
        "C5" to "激进型：适合全部风险等级产品",
    )

    fun of(level: String): String = levels[level] ?: "风险测评已过期，请重新测评"

    fun needRetest(lastTestEpochDay: Long, todayEpochDay: Long): Boolean = todayEpochDay - lastTestEpochDay > 730
}

object FeatureFlags {
    // 新柜台上线后逐步打开的功能开关，由后台下发覆盖
    private val defaults = mapOf(
        "margin_online_open" to true,
        "option_trade" to false,
        "advisor_push" to true,
        "bank_transfer_night" to false,
        "quote_level2" to false,
    )
    private val overrides = mutableMapOf<String, Boolean>()

    fun isOn(name: String): Boolean = overrides[name] ?: defaults[name] ?: false

    fun apply(remote: Map<String, Boolean>) {
        overrides.clear()
        overrides.putAll(remote.filterKeys { it in defaults.keys })
    }
}

object DemoLogin {
    fun prefill(store: SessionStore): Pair<String, String>? {
        if (AppConfig.env == AppConfig.BuildEnv.PROD) return null
        store.fundAcct = AppConfig.DEMO_FUND_ACCT
        return Pair(AppConfig.DEMO_FUND_ACCT, AppConfig.DEMO_PASSWORD)
    }
}
