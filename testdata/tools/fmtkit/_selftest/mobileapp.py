"""移动应用、小程序与公众号资料自测样本：AndroidManifest.xml、build.gradle.kts、keystore.properties、Info.plist、
微信小程序 project.config.json / app.json / ext.json、公众号运营交接文档 docx。

背景为虚构单位"澜川商业银行"的手机银行 App"澜川掌银"（Android 包名 com.lanchuan.mbank，iOS 同名 Bundle ID）。
应用标识按真实格式生成（D28）：微信系 AppID 取 wx 加 16 位十六进制、Apple Team ID 取 10 位大写字母数字、第三方 SDK 标识取定长
十六进制、支付宝 AppID 取 2014–2021 年份开头的 16 位数字、包名取反向域名（组织段是虚构单位拼音）；这些值可能与真实标识重合，
这是允许的，App 名称、小程序名与公众号名仍是虚构名称，深链只用虚构单位的自定义 scheme。AppSecret、签名口令、回调 Token 是随机值。
这些值都在 planted 里写了 normalized（命名空间:标识）与 fictional_grade。
"""
from __future__ import annotations

import random

from .. import ids
from .. import textfmt as T
from ..conventions import TEST_MARKER_LINE
from ..ooxml.docx import DocxBuilder
from . import _nt
from ._nt import DOM, ORG, P, PV

APP = ids.Val("澜川掌银", None, "N")


def _android_manifest(mb, rng, k) -> None:
    pkg, wx, um, amap, jp = k["pkg"], k["wx_open"], k["umeng_a"], k["amap_a"], k["jpush"]
    perms = ["INTERNET", "READ_PHONE_STATE", "ACCESS_FINE_LOCATION", "CAMERA", "READ_EXTERNAL_STORAGE"]
    meta = lambda n, v: ("meta-data", {"android:name": n, "android:value": str(v)}, None)   # noqa: E731
    root = ("manifest", {"xmlns:android": "http://schemas.android.com/apk/res/android", "package": str(pkg),
                         "android:versionCode": "5082", "android:versionName": "5.8.2"}, [
        ("uses-sdk", {"android:minSdkVersion": "24", "android:targetSdkVersion": "34"}, None)] +
        [("uses-permission", {"android:name": "android.permission." + p}, None) for p in perms] + [
        ("application", {"android:name": ".MBankApp", "android:label": str(APP), "android:icon": "@mipmap/ic_launcher",
                         "android:allowBackup": "true", "android:debuggable": "true",
                         "android:usesCleartextTraffic": "true"}, [
            meta("UMENG_APPKEY", um), meta("com.amap.api.v2.apikey", amap), meta("JPUSH_APPKEY", jp),
            meta("WX_APPID", wx),
            ("activity", {"android:name": ".ui.SplashActivity", "android:exported": "true"}, [
                ("intent-filter", {}, [("action", {"android:name": "android.intent.action.MAIN"}, None),
                                       ("category", {"android:name": "android.intent.category.LAUNCHER"}, None)])]),
            ("activity", {"android:name": ".wxapi.WXEntryActivity", "android:exported": "true",
                          "android:launchMode": "singleTop"}, None),
            ("activity", {"android:name": ".ui.DeepLinkActivity", "android:exported": "true"}, [
                ("intent-filter", {}, [
                    ("action", {"android:name": "android.intent.action.VIEW"}, None),
                    ("category", {"android:name": "android.intent.category.DEFAULT"}, None),
                    ("category", {"android:name": "android.intent.category.BROWSABLE"}, None),
                    ("data", {"android:scheme": "lanchuanapp", "android:host": "card"}, None),
                    ("data", {"android:scheme": "https", "android:host": "m.%s" % DOM,
                              "android:pathPrefix": "/app/open"}, None)])]),
            ("provider", {"android:name": "androidx.core.content.FileProvider",
                          "android:authorities": "%s.fileprovider" % pkg, "android:exported": "false"}, None)])])
    art = T.write_xml(root)
    pl = [PV("app_id", pkg, "manifest 根元素 package 属性", attributes={"id_kind": "package", "platform": "android"}),
          PV("mobile_app", APP, "application@android:label",
             attributes={"platform": "android", "version": "5.8.2", "debuggable": True, "allow_backup": True}),
          PV("app_id", wx, "meta-data WX_APPID", attributes={"id_kind": "appid", "role": "wechat_open_platform"}),
          PV("app_id", um, "meta-data UMENG_APPKEY", attributes={"id_kind": "sdk_key", "vendor": "umeng"}),
          PV("app_id", amap, "meta-data com.amap.api.v2.apikey", attributes={"id_kind": "sdk_key", "vendor": "amap"}),
          PV("app_id", jp, "meta-data JPUSH_APPKEY", attributes={"id_kind": "sdk_key", "vendor": "jpush"}),
          P("domain", "m.%s" % DOM, "DeepLinkActivity 的 https data 元素", fictional_grade="A"),
          PV("web_path", ids.web_path("m.%s" % DOM, "/app/open"), "data@android:pathPrefix（站点见 android:host）",
             attributes={"kind": "page"})]
    mb.add("mobile/android/AndroidManifest.xml", art, format="xml",
           scenario="手机银行 Android 工程的 AndroidManifest.xml：包名、第三方 SDK 标识、微信 AppID、深链与可调试可备份开关",
           planted=pl, risks=[])


def _gradle(mb, rng, k) -> str:
    pkg, wx, um, amap = k["pkg"], k["wx_open"], k["umeng_a"], k["amap_a"]
    store_pw = ids.strong_password(rng, 14)
    secret = ids.app_secret(rng)
    code = '''plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "{{PKG}}"
    compileSdk = 34

    defaultConfig {
        applicationId = "{{PKG}}"
        minSdk = 24
        targetSdk = 34
        versionCode = 5082
        versionName = "5.8.2"
        manifestPlaceholders["UMENG_APPKEY"] = "{{UMENG}}"
        manifestPlaceholders["AMAP_KEY"] = "{{AMAP}}"
        buildConfigField("String", "API_BASE", "\\"https://mapi.{{DOM}}/\\"")
        buildConfigField("String", "DEEPLINK_BASE", "\\"lanchuanapp://card\\"")
        buildConfigField("String", "WX_APPID", "\\"{{WX}}\\"")
        // 微信开放平台应用密钥，联调时临时写在这里
        buildConfigField("String", "WX_APPSECRET", "\\"{{SECRET}}\\"")
    }

    signingConfigs {
        create("release") {
            storeFile = file("../keystore/lanchuan-release.jks")
            storePassword = "{{PW}}"
            keyAlias = "lanchuan"
            keyPassword = "{{PW}}"
        }
    }
}

repositories {
    maven { url = uri("https://nexus.{{DOM}}/repository/maven-public/") }
}
'''
    for a, b in (("{{PKG}}", str(pkg)), ("{{UMENG}}", str(um)), ("{{AMAP}}", str(amap)), ("{{DOM}}", DOM),
                 ("{{WX}}", str(wx)), ("{{SECRET}}", secret), ("{{PW}}", store_pw)):
        code = code.replace(a, b)
    pl = [PV("app_id", pkg, "applicationId 与 namespace", attributes={"id_kind": "package", "platform": "android"}),
          PV("app_id", wx, "buildConfigField WX_APPID", attributes={"id_kind": "appid"}),
          PV("app_id", um, "manifestPlaceholders UMENG_APPKEY", attributes={"id_kind": "sdk_key", "vendor": "umeng"}),
          PV("app_id", amap, "manifestPlaceholders AMAP_KEY", attributes={"id_kind": "sdk_key", "vendor": "amap"}),
          P("url", "https://mapi.%s/" % DOM, "buildConfigField API_BASE", fictional_grade="A",
            attributes={"url_kind": "api_base"}),
          P("url", "lanchuanapp://card", "buildConfigField DEEPLINK_BASE", fictional_grade="N",
            attributes={"url_kind": "deeplink"}),
          P("credential", secret, "buildConfigField WX_APPSECRET", fictional_grade="A",
            attributes={"credential_kind": "app_secret"}),
          P("credential", store_pw, "signingConfigs.release 的 storePassword 与 keyPassword", fictional_grade="A",
            attributes={"credential_kind": "keystore_password"})]
    mb.add("mobile/android/build.gradle.kts", T.write_source(code, "kt", ext="kts"), format="kt",
           scenario="手机银行 Android 模块的 Kotlin DSL 构建脚本：签名口令与微信开放平台 AppSecret 写在脚本里，同时有包名、SDK 标识与自有深链基址",
           planted=pl, risks=["plaintext_credential"])
    return store_pw


def _keystore_props(mb, rng, k, store_pw: str) -> None:
    art = T.write_properties([("storeFile", "../keystore/lanchuan-release.jks"), ("storePassword", store_pw),
                              ("keyAlias", "lanchuan"), ("keyPassword", store_pw)],
                             comments=["签名配置（本地使用，不要提交）"])
    mb.add("mobile/android/keystore.properties", art, format="properties",
           scenario="Android 发布签名配置 keystore.properties，签名库口令与 build.gradle.kts 中硬编码的口令相同",
           planted=[P("credential", store_pw, "storePassword 与 keyPassword", "与 mobile/android/build.gradle.kts 中的口令相同",
                      fictional_grade="A", attributes={"credential_kind": "keystore_password"})],
           risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])


def _info_plist(mb, rng, k) -> None:
    pkg, wx, um, amap, team = k["pkg"], k["wx_open"], k["umeng_i"], k["amap_i"], k["team"]
    obj = {"CFBundleIdentifier": str(pkg), "CFBundleName": "MBank", "CFBundleDisplayName": str(APP),
           "CFBundleShortVersionString": "5.8.2", "CFBundleVersion": "5082",
           "CFBundleURLTypes": [{"CFBundleURLName": "wechat", "CFBundleURLSchemes": [str(wx)]},
                                {"CFBundleURLName": "lanchuan", "CFBundleURLSchemes": ["lanchuanapp"]}],
           "NSAppTransportSecurity": {"NSExceptionDomains": {"mapi.%s" % DOM: {
               "NSExceptionAllowsInsecureHTTPLoads": True, "NSIncludesSubdomains": True}}},
           "UMengAppKey": str(um), "AMapApiKey": str(amap), "AppleTeamIdentifier": str(team),
           "LCDeepLinkBase": "lanchuanapp://card/apply?src=push",
           "NSCameraUsageDescription": "用于扫码与人脸核身", "NSLocationWhenInUseUsageDescription": "用于查找附近网点"}
    ios_pkg = ids.Val(str(pkg), "ios:%s" % pkg, pkg.grade)
    pl = [PV("app_id", ios_pkg, "CFBundleIdentifier", attributes={"id_kind": "bundle", "platform": "ios"}),
          PV("mobile_app", APP, "CFBundleDisplayName", attributes={"platform": "ios", "version": "5.8.2"}),
          PV("app_id", wx, "CFBundleURLTypes 的 wechat scheme", attributes={"id_kind": "appid"}),
          PV("app_id", team, "AppleTeamIdentifier", attributes={"id_kind": "team"}),
          PV("app_id", um, "UMengAppKey", attributes={"id_kind": "sdk_key", "vendor": "umeng"}),
          PV("app_id", amap, "AMapApiKey", attributes={"id_kind": "sdk_key", "vendor": "amap"}),
          P("url", "lanchuanapp://card/apply?src=push", "LCDeepLinkBase", fictional_grade="N",
            attributes={"url_kind": "deeplink"}),
          P("domain", "mapi.%s" % DOM, "NSExceptionDomains 键", fictional_grade="A")]
    mb.add("mobile/ios/Info.plist", T.write_plist(obj, fmt="xml"), format="plist",
           scenario="手机银行 iOS 工程的 Info.plist：Bundle ID、微信 URL scheme 与自有深链（lanchuanapp://）、Team ID、SDK 标识，ATS 对网关域名放行明文",
           planted=pl, risks=[])


def _miniprogram(mb, rng, k) -> None:
    wx, plugin = k["wx_mp"], k["wx_plugin"]
    name = ids.Val("澜川银行信用卡中心", None, "N")
    art = T.write_json({"description": "项目配置文件", "packOptions": {"ignore": [], "include": []},
                        "setting": {"urlCheck": False, "es6": True, "enhance": True, "minified": True},
                        "compileType": "miniprogram", "libVersion": "3.4.6", "appid": str(wx),
                        "projectname": "lanchuan-card-center", "condition": {}})
    mb.add("mobile/mp/wechat/project.config.json", art, format="json",
           scenario="微信开发者工具的小程序 project.config.json：AppID 与关闭域名校验的开关",
           planted=[PV("app_id", wx, "appid", attributes={"id_kind": "appid", "platform": "wechat"})], risks=[],
           )
    art = T.write_json({"pages": ["pages/index/index", "pages/card/apply", "pages/card/bill", "pages/mine/mine"],
                        "window": {"navigationBarTitleText": str(name), "navigationBarBackgroundColor": "#c8102e"},
                        "permission": {"scope.userLocation": {"desc": "用于查找附近网点"}},
                        "requiredPrivateInfos": ["getLocation"],
                        "plugins": {"live-player-plugin": {"version": "1.3.5", "provider": str(plugin)}},
                        "sitemapLocation": "sitemap.json"})
    mb.add("mobile/mp/wechat/app.json", art, format="json",
           scenario="微信小程序 app.json：页面清单、导航栏标题（小程序名称）与第三方插件的提供方 AppID",
           planted=[PV("mini_program", name, "window.navigationBarTitleText",
                       attributes={"platform": "wechat", "mp_kind": "mini_program"}),
                    PV("app_id", plugin, "plugins.live-player-plugin.provider",
                       attributes={"id_kind": "appid", "role": "plugin_provider"})], risks=[])
    art = T.write_json({"extEnable": True, "extAppid": str(wx), "directCommit": False,
                        "ext": {"apiBase": "https://mapi.%s/v2" % DOM, "h5Domain": "https://h5.%s" % DOM,
                                "uploadDomain": "https://upload.%s" % DOM, "socketDomain": "wss://ws.%s" % DOM}})
    mb.add("mobile/mp/wechat/ext.json", art, format="json",
           scenario="第三方平台代开发小程序的 ext.json：extAppid 与后台合法域名清单",
           planted=[PV("app_id", wx, "extAppid", attributes={"id_kind": "appid", "platform": "wechat"}),
                    P("domain", "mapi.%s" % DOM, "ext.apiBase", fictional_grade="A",
                      attributes={"role": "mp_legal_domain"}),
                    P("domain", "h5.%s" % DOM, "ext.h5Domain", fictional_grade="A", attributes={"role": "mp_legal_domain"}),
                    P("domain", "upload.%s" % DOM, "ext.uploadDomain", fictional_grade="A",
                      attributes={"role": "mp_legal_domain"}),
                    P("domain", "ws.%s" % DOM, "ext.socketDomain", fictional_grade="A",
                      attributes={"role": "mp_legal_domain"})], risks=[])


def _handover_docx(mb, rng, k) -> None:
    oa, oa2, mp, ali, corp = k["wx_oa"], k["wx_oa2"], k["wx_mp"], k["alipay"], k["wecom"]
    n_oa = ids.Val("澜川银行信用卡", None, "N")
    n_oa2 = ids.Val("澜川银行财富", None, "N")
    n_vc = ids.Val("澜川银行金融课堂", None, "N")
    n_life = ids.Val("澜川银行生活号", None, "N")
    n_mp = ids.Val("澜川银行信用卡中心（微信小程序）", None, "N")
    n_wecom = ids.Val("澜川设备巡检（企业微信自建应用）", None, "N")
    sec1, sec2, sec3 = ids.app_secret(rng), ids.app_secret(rng), ids.app_secret(rng)
    token, aes = ids.app_secret(rng)[:24], ids.encoding_aes_key(rng)
    cb = "https://wx.%s/callback/service" % DOM
    p1, p2, p3 = (ids.person_name(rng) for _ in range(3))
    wxid1, wxid2 = ids.wechat_id(rng), ids.wechat_id(rng)
    qq1, qq2 = ids.qq_number(rng), ids.qq_number(rng)
    wb, dy = ids.social_handle(rng, "weibo"), ids.social_handle(rng, "douyin")
    room, qqg = ids.wechat_room(rng), ids.qq_group(rng)
    gname = ids.chat_group_name(rng)
    icp, psb = ids.icp_number(rng, "沪", 1), ids.psb_number(rng, "沪")
    tel, sc = ids.telecom_license(rng), ids.softcopyright_number(rng)
    b = DocxBuilder(author=p1)
    b.title("澜川银行新媒体账号运营交接文档")
    b.paragraph([TEST_MARKER_LINE])
    b.paragraph("交接日期 2024-05-20，原运营负责人%s，接手人%s。本文档含开放平台密钥，仅限交接双方留存。" % (p1, p2))
    b.heading("一、账号概览", 1)
    b.table([["账号", "名称", "开放平台标识", "说明"],
             ["微信服务号", str(n_oa), str(oa), "已认证，主体为%s" % ORG],
             ["微信订阅号", str(n_oa2), str(oa2), "每周推送理财资讯"],
             ["微信视频号", str(n_vc), "—", "直播与短视频"],
             ["支付宝生活号", str(n_life), str(ali), "还款提醒与优惠券"],
             ["微信小程序", str(n_mp), str(mp), "信用卡申请与账单查询"],
             ["手机银行 App", str(APP), str(k["wx_open"]), "微信开放平台移动应用，Android 与 iOS 共用，用于微信登录与分享"],
             ["企业微信应用", str(n_wecom), str(corp), "AgentId 1000005，网点设备巡检"]])
    b.heading("二、服务器配置与密钥", 1)
    b.paragraph("服务号消息回调地址：%s" % cb)
    b.table([["项目", "值"], ["服务号 AppSecret", sec1], ["订阅号 AppSecret", sec2], ["小程序 AppSecret", sec3],
             ["回调 Token", token], ["EncodingAESKey", aes]])
    b.heading("三、运营人员与联系方式", 1)
    b.table([["姓名", "微信号", "QQ", "职责"], [p1, str(wxid1), str(qq1), "原负责人，已调岗"],
             [p2, str(wxid2), str(qq2), "接手人，负责服务号与小程序"], [p3, "—", "—", "审核发布"]])
    b.paragraph("官方微博：%s；官方抖音号：%s。" % (wb, dy))
    b.heading("四、值班群", 1)
    b.paragraph("企业微信客服群 %s（群名：%s），QQ 应急群 %s。" % (room, gname, qqg))
    b.heading("五、备案与资质", 1)
    b.table([["类别", "编号"], ["ICP 备案（wx.%s）" % DOM, str(icp)], ["公安联网备案", str(psb)],
             ["增值电信业务经营许可证", str(tel)], ["小程序软件著作权", str(sc)]])
    b.heading("六、注意事项", 1)
    b.bullets(["AppSecret 按季度重置，重置后同步更新运营后台", "回调 Token 只在服务端保存", "不得在个人微信里转发本文档"])
    b.properties(title="澜川银行新媒体账号运营交接文档", author=p1, last_modified_by=p2, company=ORG)
    pl = [PV("official_account", n_oa, "一、账号概览 第 2 行", attributes={"platform": "wechat", "account_type": "service", "verified": True}),
          PV("official_account", n_oa2, "一、账号概览 第 3 行", attributes={"platform": "wechat", "account_type": "subscription"}),
          PV("official_account", n_vc, "一、账号概览 第 4 行", attributes={"platform": "wechat", "account_type": "video_channel"}),
          PV("official_account", n_life, "一、账号概览 第 5 行", attributes={"platform": "alipay"}),
          PV("mini_program", n_mp, "一、账号概览 第 6 行", attributes={"platform": "wechat", "mp_kind": "mini_program"}),
          PV("mini_program", n_wecom, "一、账号概览 第 8 行", attributes={"platform": "wecom", "mp_kind": "workplace_app"}),
          PV("app_id", oa, "一、账号概览 第 2 行", attributes={"id_kind": "appid"}),
          PV("app_id", oa2, "一、账号概览 第 3 行", attributes={"id_kind": "appid"}),
          PV("app_id", ali, "一、账号概览 第 5 行", attributes={"id_kind": "appid", "platform": "alipay"}),
          PV("app_id", mp, "一、账号概览 第 6 行", attributes={"id_kind": "appid"}),
          PV("mobile_app", APP, "一、账号概览 第 7 行", attributes={"platform": "android"}),
          PV("app_id", k["wx_open"], "一、账号概览 第 7 行", attributes={"id_kind": "appid", "role": "wechat_open_platform"}),
          PV("app_id", corp, "一、账号概览 第 8 行", attributes={"id_kind": "corp"}),
          P("credential", sec1, "二、密钥表 服务号 AppSecret", fictional_grade="A", attributes={"credential_kind": "app_secret"}),
          P("credential", sec2, "二、密钥表 订阅号 AppSecret", fictional_grade="A", attributes={"credential_kind": "app_secret"}),
          P("credential", sec3, "二、密钥表 小程序 AppSecret", fictional_grade="A", attributes={"credential_kind": "app_secret"}),
          P("credential", token, "二、密钥表 回调 Token", fictional_grade="A", attributes={"credential_kind": "callback_token"}),
          P("credential", aes, "二、密钥表 EncodingAESKey", fictional_grade="A",
            attributes={"credential_kind": "encoding_aes_key"}),
          P("url", cb, "二、服务器配置 回调地址", fictional_grade="A", attributes={"url_kind": "callback"}),
          P("person", p1, "交接说明与三、运营人员"), P("person", p2, "交接说明与三、运营人员"), P("person", p3, "三、运营人员"),
          PV("social_account", wxid1, "三、运营人员 第 2 行", attributes={"id_kind": "wxid"}),
          PV("social_account", wxid2, "三、运营人员 第 3 行", attributes={"id_kind": "wxid"}),
          PV("social_account", qq1, "三、运营人员 第 2 行", attributes={"id_kind": "uin"}),
          PV("social_account", qq2, "三、运营人员 第 3 行", attributes={"id_kind": "uin"}),
          PV("social_account", wb, "三、运营人员 下方段落（官方微博）", attributes={"id_kind": "custom_id"}),
          PV("social_account", dy, "三、运营人员 下方段落（官方抖音号）", attributes={"id_kind": "custom_id"}),
          PV("chat_group", room, "四、值班群 企业微信客服群", attributes={"platform": "wechat"}),
          PV("chat_group", gname, "四、值班群 群名", attributes={"platform": "wechat"}),
          PV("chat_group", qqg, "四、值班群 QQ 应急群", attributes={"platform": "qq"}),
          PV("filing_number", icp, "五、备案与资质 第 2 行", attributes={"filing_kind": "icp"}),
          PV("filing_number", psb, "五、备案与资质 第 3 行", attributes={"filing_kind": "psb"}),
          PV("filing_number", tel, "五、备案与资质 第 4 行", attributes={"filing_kind": "telecom_license"}),
          PV("filing_number", sc, "五、备案与资质 第 5 行", attributes={"filing_kind": "softcopyright"}),
          P("domain", "wx.%s" % DOM, "二、服务器配置 回调地址与五、备案表", fictional_grade="A")]
    mb.add("mobile/公众号运营交接文档.docx", b.build(), format="docx",
           scenario="新媒体运营交接文档：服务号、订阅号、视频号、生活号、小程序的 AppID 与 AppSecret、回调 Token、运营人员联系方式与备案号",
           features=["doc_properties"], planted=pl, risks=["plaintext_credential"])


def run(mb, rng: random.Random) -> None:
    """生成 mobile/ 下的样本并登记 manifest。"""
    k = {"pkg": ids.app_package(rng, app="mbank"), "wx_open": ids.wechat_appid(rng), "wx_oa": ids.wechat_appid(rng),
         "wx_oa2": ids.wechat_appid(rng), "wx_mp": ids.wechat_appid(rng), "wx_plugin": ids.wechat_appid(rng),
         "umeng_a": ids.sdk_key(rng, "umeng"), "umeng_i": ids.sdk_key(rng, "umeng"),
         "amap_a": ids.sdk_key(rng, "amap"), "amap_i": ids.sdk_key(rng, "amap"), "jpush": ids.sdk_key(rng, "jpush"),
         "team": ids.apple_team_id(rng), "alipay": ids.alipay_appid(rng), "wecom": ids.wecom_corpid(rng)}
    _android_manifest(mb, rng, k)
    store_pw = _gradle(mb, rng, k)
    _keystore_props(mb, rng, k, store_pw)
    _info_plist(mb, rng, k)
    _miniprogram(mb, rng, k)
    _handover_docx(mb, rng, k)
