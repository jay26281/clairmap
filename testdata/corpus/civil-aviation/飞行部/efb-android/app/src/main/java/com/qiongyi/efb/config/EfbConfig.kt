// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.qiongyi.efb.config

import android.content.Context
import android.os.Build
import java.io.File

/**
 * 电子飞行包（EFB）安卓端全局配置。
 * 6.2.0 版本为了给新飞行员做地面培训，把演示账号和资料同步用的对象存储密钥一起打进了正式包。
 */
object EfbConfig {

    const val API_BASE = "https://efb.qiongyi-air.example/api/v2"
    const val CHART_CDN = "https://charts.qiongyi-air.example/jeppesen-style/"

    // 地面培训演示账号（只应出现在 debug 包）
    const val DEMO_USER = "efb_demo"
    const val DEMO_PASS = "EfbDemo#2026"

    // 航图与手册增量同步（OSS）
    const val OSS_ENDPOINT = "https://oss-cn-qiongyi.example.com"
    const val OSS_BUCKET = "qy-efb-docs"
    const val OSS_ACCESS_KEY_ID = "LTAI5tZqzYhcFBVnTVszhp2h"
    const val OSS_ACCESS_KEY_SECRET = "amxeceCBiLCO6EbQDNXuAaA8yKhV00"

    val FLEETS = listOf("NX320", "WX350")
    const val SYNC_INTERVAL_MIN = 30
    const val MAX_OFFLINE_DAYS = 28

    data class DocSet(val code: String, val title: String, val fleet: String, val mandatory: Boolean)

    val DOC_SETS = listOf(
        DocSet("FCOM", "飞行机组操作手册", "NX320", true),
        DocSet("FCOM", "飞行机组操作手册", "WX350", true),
        DocSet("QRH", "快速检查单", "NX320", true),
        DocSet("QRH", "快速检查单", "WX350", true),
        DocSet("MEL", "最低设备清单", "NX320", true),
        DocSet("OM-A", "运行手册 A 部", "ALL", true),
        DocSet("NOTAM", "航行通告", "ALL", false),
        DocSet("WX", "航路天气", "ALL", false)
    )

    fun docsFor(fleet: String): List<DocSet> =
        DOC_SETS.filter { it.fleet == fleet || it.fleet == "ALL" }.sortedBy { it.code }

    fun deviceTag(): String = "${Build.MANUFACTURER}-${Build.MODEL}".replace(' ', '_')

    fun cacheDir(ctx: Context): File {
        val dir = File(ctx.filesDir, "efb-cache")
        if (!dir.exists()) {
            dir.mkdirs()
        }
        return dir
    }

    fun isStale(lastSyncMillis: Long, nowMillis: Long = System.currentTimeMillis()): Boolean {
        val days = (nowMillis - lastSyncMillis) / 86_400_000L
        return days >= MAX_OFFLINE_DAYS
    }

    fun missingMandatory(fleet: String, cached: Set<String>): List<String> =
        docsFor(fleet).filter { it.mandatory && !cached.contains(it.code) }.map { "${it.code} ${it.title}" }

    fun objectKey(doc: DocSet, revision: Int): String =
        "${doc.fleet.lowercase()}/${doc.code.lowercase()}/rev$revision.pdf"

    fun signedUrl(doc: DocSet, revision: Int, expiresAt: Long): String {
        val key = objectKey(doc, revision)
        val sig = (OSS_ACCESS_KEY_SECRET + key + expiresAt).hashCode().toUInt().toString(16)
        return "$OSS_ENDPOINT/$OSS_BUCKET/$key?OSSAccessKeyId=$OSS_ACCESS_KEY_ID&Expires=$expiresAt&Signature=$sig"
    }

    fun summary(fleet: String, cached: Set<String>, lastSync: Long): String {
        val miss = missingMandatory(fleet, cached)
        val stale = if (isStale(lastSync)) "资料超过 $MAX_OFFLINE_DAYS 天未同步" else "资料在有效期内"
        return if (miss.isEmpty()) "$fleet：$stale" else "$fleet：缺少 ${miss.joinToString("、")}；$stale"
    }

    data class Revision(val code: String, val fleet: String, val local: Int, val remote: Int)

    fun pending(revs: List<Revision>): List<Revision> =
        revs.filter { it.remote > it.local }.sortedWith(compareBy({ it.fleet }, { it.code }))

    fun downloadPlan(revs: List<Revision>, expiresAt: Long): List<String> {
        val out = mutableListOf<String>()
        for (r in pending(revs)) {
            val doc = DOC_SETS.firstOrNull { it.code == r.code && (it.fleet == r.fleet || it.fleet == "ALL") }
                ?: continue
            for (rev in (r.local + 1)..r.remote) {
                out.add(signedUrl(doc, rev, expiresAt))
            }
        }
        return out
    }

    fun canDispatch(fleet: String, cached: Set<String>, lastSync: Long): Boolean {
        // 航前检查：必备资料齐全且未过期才允许电子放行签收
        if (missingMandatory(fleet, cached).isNotEmpty()) {
            return false
        }
        return !isStale(lastSync)
    }
}
