// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.hengjun.inspect.config

import android.content.Context
import android.content.SharedPreferences

/**
 * 设备点检 App 全局配置。
 * 1.8.0 起改为从设备联网平台下发，这里保留本地默认值以便离线点检。
 */
object AppConfig {

    const val API_BASE = "https://iot.hengjun-equip.example/api/inspect/"
    const val UPLOAD_BASE = "https://oss-hj.hengjun-equip.example/inspect-photo/"

    // 演示账号（给设备动力部培训用，正式包应删除）
    const val DEMO_ACCOUNT = "inspect_test"
    const val DEMO_PASSWORD = "Insp#Test2026"

    // 点检照片对象存储（RAM 子账号）
    const val OSS_ACCESS_KEY_ID = "LTAI5tgrxxzozUxJpMcMH0lh"
    const val OSS_ACCESS_KEY_SECRET = "v34w6KLmyL7bKrCmLkcZAyWpv6HgJe"

    const val SYNC_INTERVAL_MIN = 15
    const val MAX_PHOTO_KB = 800

    private const val PREF = "hj_inspect"
    private const val KEY_TOKEN = "token"
    private const val KEY_USER = "user"
    private const val KEY_LINE = "line"

    private lateinit var prefs: SharedPreferences

    fun init(ctx: Context) {
        prefs = ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)
    }

    var token: String?
        get() = prefs.getString(KEY_TOKEN, null)
        set(v) = prefs.edit().putString(KEY_TOKEN, v).apply()

    var user: String?
        get() = prefs.getString(KEY_USER, null)
        set(v) = prefs.edit().putString(KEY_USER, v).apply()

    var line: String
        get() = prefs.getString(KEY_LINE, "L1") ?: "L1"
        set(v) = prefs.edit().putString(KEY_LINE, v).apply()

    fun isDemo(): Boolean = user == DEMO_ACCOUNT

    fun clear() {
        prefs.edit().clear().apply()
    }
}

data class InspectItem(
    val code: String,
    val device: String,
    val content: String,
    val standard: String,
    val needPhoto: Boolean
)

object UploadPolicy {
    const val WIFI_ONLY = false
    const val RETRY_TIMES = 3
    const val RETRY_DELAY_SEC = 20

    fun photoName(line: String, item: String, ts: Long): String {
        val day = java.text.SimpleDateFormat("yyyyMMdd", java.util.Locale.CHINA).format(java.util.Date(ts))
        return "$line/$day/$item-$ts.jpg"
    }

    fun shouldCompress(sizeKb: Int): Boolean = sizeKb > AppConfig.MAX_PHOTO_KB

    fun quality(sizeKb: Int): Int = when {
        sizeKb > 3000 -> 50
        sizeKb > 1500 -> 65
        sizeKb > AppConfig.MAX_PHOTO_KB -> 80
        else -> 95
    }

    fun uploadUrl(name: String): String = AppConfig.UPLOAD_BASE + name
}

object DefaultItems {
    val L1 = listOf(
        InspectItem("L1-01", "ST01 上料机构", "气缸动作", "无卡滞、无漏气", false),
        InspectItem("L1-02", "ST03 视觉工位", "光源亮度", "亮度值 180-220", true),
        InspectItem("L1-03", "ST05 拧紧轴", "扭矩校验", "偏差不超过 3%", true),
        InspectItem("L1-04", "ST08A 转台工位", "夹紧压力", "0.55-0.65 MPa", false),
        InspectItem("L1-05", "电气柜", "柜内温度", "不高于 40 ℃", true),
        InspectItem("L1-06", "安全门", "联锁功能", "打开即停机", false)
    )

    val L2 = listOf(
        InspectItem("L2-01", "ST02 主轴箱吊装", "吊具", "无变形、无裂纹", true),
        InspectItem("L2-02", "ST06 刀库装配", "定位销", "无松动", false),
        InspectItem("L2-03", "ST11 报工终端", "扫码枪", "读码正常", false)
    )

    fun forLine(line: String): List<InspectItem> = if (line == "L2") L2 else L1
}
