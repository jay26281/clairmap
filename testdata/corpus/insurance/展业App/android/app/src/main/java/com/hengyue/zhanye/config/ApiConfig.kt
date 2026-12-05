// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.hengyue.zhanye.config

import android.content.Context
import android.content.SharedPreferences

/**
 * 恒岳展业 App 网络与第三方 SDK 配置。
 * 5.1.3 版本：演示账号原本只在 debug 包里，合并分支时被带进了 release。
 */
object ApiConfig {
    const val BASE_URL = "https://zhanye.hengyue-life.example/api"
    const val CONNECT_TIMEOUT_SECONDS = 10L
    const val READ_TIMEOUT_SECONDS = 30L

    // 营业部演示用代理人账号
    const val DEMO_AGENT_CODE = "A9999001"
    const val DEMO_PASSWORD = "Test#Zy2026"

    // 电子保单与影像上传对象存储（华为云）
    const val OBS_ENDPOINT = "https://obs.cn-east-3.example-cloud.example"
    const val OBS_BUCKET = "hy-zhanye-upload"
    const val OBS_ACCESS_KEY_ID = "7SIX1L10CCQBTAMZTJ3W"
    const val OBS_SECRET_ACCESS_KEY = "iq72VBLhICxbX6zOi7f0j9SlxaLapRlF5S3cDcEF"

    private const val PREF = "zhanye_cfg"
    private const val KEY_ENV = "env"
    private const val KEY_LAST_AGENT = "last_agent"

    enum class Env(val baseUrl: String) {
        PROD(BASE_URL),
        UAT("https://zhanye-uat.hengyue-life.example/api"),
        DEV("http://10.41.20.28:8080/api")
    }

    private fun prefs(ctx: Context): SharedPreferences =
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)

    fun currentEnv(ctx: Context): Env {
        val name = prefs(ctx).getString(KEY_ENV, Env.PROD.name) ?: Env.PROD.name
        return runCatching { Env.valueOf(name) }.getOrDefault(Env.PROD)
    }

    fun switchEnv(ctx: Context, env: Env) {
        prefs(ctx).edit().putString(KEY_ENV, env.name).apply()
    }

    fun rememberAgent(ctx: Context, agentCode: String) {
        prefs(ctx).edit().putString(KEY_LAST_AGENT, agentCode).apply()
    }

    fun lastAgent(ctx: Context): String? = prefs(ctx).getString(KEY_LAST_AGENT, null)

    fun isDemo(agentCode: String): Boolean = agentCode == DEMO_AGENT_CODE

    fun uploadKey(policyNo: String, page: Int): String {
        val month = if (policyNo.length >= 10) policyNo.substring(4, 10) else "000000"
        return "proposal/$month/$policyNo/p${"%02d".format(page)}.jpg"
    }

    fun userAgent(versionName: String, sdk: Int): String =
        "HengyueZhanye/$versionName (Android $sdk)"

    data class FaceCheckConfig(
        val minScore: Int = 80,
        val maxRetries: Int = 3,
        val livenessActions: List<String> = listOf("blink", "nod")
    )

    val faceCheck = FaceCheckConfig()

    data class UploadPolicy(
        val maxImageKb: Int = 800,
        val jpegQuality: Int = 85,
        val wifiOnlyForVideo: Boolean = true
    )

    val upload = UploadPolicy()

    fun validateAgentCode(code: String): Boolean = Regex("^A\\d{7}$").matches(code)

    fun maskIdNo(idNo: String): String =
        if (idNo.length == 18) idNo.substring(0, 6) + "********" + idNo.substring(14) else idNo

    fun maskMobile(mobile: String): String =
        if (mobile.length == 11) mobile.substring(0, 3) + "****" + mobile.substring(7) else mobile

    /** 电子投保各步骤，用于埋点与断点续投 */
    enum class ProposalStep(val title: String) {
        PRODUCT("选择产品"),
        HOLDER("投保人信息"),
        INSURED("被保险人信息"),
        BENEFICIARY("受益人"),
        HEALTH("健康告知"),
        PAYMENT("缴费账户"),
        FACE("人脸核身"),
        RECORD("双录"),
        SIGN("电子签名"),
        SUBMIT("提交核保")
    }

    fun nextStep(step: ProposalStep): ProposalStep? {
        val all = ProposalStep.values()
        val i = all.indexOf(step)
        return if (i >= 0 && i + 1 < all.size) all[i + 1] else null
    }

    fun requiresRecord(product: String, holderAge: Int): Boolean {
        val annuityOrUl = product == "HY-AN02" || product == "HY-UL04"
        return annuityOrUl || holderAge >= 60
    }

    fun healthQuestionCount(product: String): Int = when (product) {
        "HY-CI03" -> 12
        "HY-MD05" -> 9
        "HY-WL01", "HY-TL07" -> 7
        else -> 4
    }

    fun premiumBand(annualPremium: Double): String = when {
        annualPremium >= 200_000 -> "需财务核保"
        annualPremium >= 50_000 -> "高额件"
        else -> "普通件"
    }
}
