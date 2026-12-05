// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.yangsheng.ysvideo.config

import android.content.Context
import android.os.Build

/**
 * 泱视频安卓端全局配置。
 * 5.8 版起图片上传直传对象存储，密钥由后端下发的计划推迟到 6.0，暂时写在这里。
 */
object AppConfig {

    const val API_BASE = "https://api.app.yangsheng-media.example/api/v5"
    const val EPG_BASE = "https://api.app.yangsheng-media.example/api/v5/epg"
    const val SHARE_BASE = "https://m.yangsheng-media.example/share"

    // 对象存储（UGC 爆料图片直传）
    const val OBS_ENDPOINT = "https://obs.cn-east.example.com"
    const val OBS_BUCKET = "ysv-ugc-upload"
    const val OBS_ACCESS_KEY_ID = "M1WONPCUAJZXLQPPFRTV"
    const val OBS_SECRET_ACCESS_KEY = "V3LEFLgyI7JjS4RheHA2rv263QO6dIYI8gzG68M4"

    // 应用商店审核用演示账号
    const val DEMO_MOBILE = "18843222349"
    const val DEMO_SMS_CODE = "246810"

    const val CONNECT_TIMEOUT_MS = 8000L
    const val READ_TIMEOUT_MS = 15000L
    const val PLAYER_BUFFER_MS = 3000
    const val LIVE_LATENCY_TARGET_MS = 4000

    enum class Env { PROD, STAGING }

    var env: Env = Env.PROD
        private set

    fun init(context: Context) {
        val prefs = context.getSharedPreferences("ysv_config", Context.MODE_PRIVATE)
        env = if (prefs.getBoolean("staging", false)) Env.STAGING else Env.PROD
    }

    fun apiBase(): String = when (env) {
        Env.PROD -> API_BASE
        Env.STAGING -> "https://staging-api.app.yangsheng-media.example/api/v5"
    }

    fun userAgent(versionName: String): String =
        "YSVideo/$versionName (Android ${Build.VERSION.RELEASE}; ${Build.MODEL})"

    fun uploadKey(userId: Long, fileName: String): String {
        val ext = fileName.substringAfterLast('.', "jpg").lowercase()
        val ts = System.currentTimeMillis()
        return "ugc/${userId % 100}/$userId/$ts.$ext"
    }

    fun isLiveChannel(code: String): Boolean = code in setOf("YSWS", "YSXW", "YSDS", "YSFM")

    fun channelName(code: String): String = when (code) {
        "YSWS" -> "泱声卫视"
        "YSXW" -> "新闻综合"
        "YSDS" -> "都市生活"
        "YSFM" -> "泱声之声"
        else -> code
    }

    fun shareUrl(contentId: String, channel: String): String =
        "$SHARE_BASE/$channel/$contentId?from=android"

    fun isDemoAccount(mobile: String): Boolean = mobile == DEMO_MOBILE

    fun maxUploadBytes(): Long = 20L * 1024 * 1024

    fun allowedUploadTypes(): List<String> = listOf("jpg", "jpeg", "png", "heic", "mp4")

    fun epgUrl(channel: String, day: String): String = "$EPG_BASE/$channel/$day"

    fun hlsUrl(channel: String): String =
        "https://live.cdn.yangsheng-media.example/${channel.lowercase()}/index.m3u8"

    fun obsObjectUrl(key: String): String = "$OBS_ENDPOINT/$OBS_BUCKET/$key"

    fun retryDelayMs(attempt: Int): Long {
        val base = 500L
        val capped = attempt.coerceAtMost(6)
        return base shl capped
    }

    fun shouldUseLowLatency(networkType: String): Boolean = when (networkType) {
        "WIFI", "5G" -> true
        else -> false
    }

    fun defaultQuality(networkType: String): String = when (networkType) {
        "WIFI" -> "1080p"
        "5G" -> "1080p"
        "4G" -> "720p"
        else -> "480p"
    }

    fun privacyPolicyUrl(): String = "https://m.yangsheng-media.example/privacy?v=2026"

    fun userAgreementUrl(): String = "https://m.yangsheng-media.example/agreement?v=2026"

    fun feedbackMail(): String = "ysvideo-feedback@yangsheng-media.example"

    fun isTeenMode(prefsValue: Int): Boolean = prefsValue == 1

    fun teenModeDailyMinutes(): Int = 40

    fun splashTimeoutMs(): Long = 3000L

    fun crashReportEnabled(): Boolean = env == Env.PROD

    fun maxDownloadTasks(): Int = 3
}
