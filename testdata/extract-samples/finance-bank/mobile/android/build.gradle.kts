// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "com.lanchuan.mbank"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.lanchuan.mbank"
        minSdk = 24
        targetSdk = 34
        versionCode = 5082
        versionName = "5.8.2"
        manifestPlaceholders["UMENG_APPKEY"] = "f98a9d38c42683a92a2d8aa1"
        manifestPlaceholders["AMAP_KEY"] = "9254430994bf9bbc5e65986b9dc5bdbe"
        buildConfigField("String", "API_BASE", "\"https://mapi.lanchuan-bank.example/\"")
        buildConfigField("String", "DEEPLINK_BASE", "\"lanchuanapp://card\"")
        buildConfigField("String", "WX_APPID", "\"wxe938e4ef01215e15\"")
        // 微信开放平台应用密钥，联调时临时写在这里
        buildConfigField("String", "WX_APPSECRET", "\"eec1f2b33558fcab2eb8d20bd868f20d\"")
    }

    signingConfigs {
        create("release") {
            storeFile = file("../keystore/lanchuan-release.jks")
            storePassword = "!LpQ-C3NYPn#qy"
            keyAlias = "lanchuan"
            keyPassword = "!LpQ-C3NYPn#qy"
        }
    }
}

repositories {
    maven { url = uri("https://nexus.lanchuan-bank.example/repository/maven-public/") }
}
