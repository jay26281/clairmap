//! 用虚构夹具从真实 CLI 导入、解析、抽取并查询图谱（ADR-0045 D152）。
//! 需要 CLAIRMAP_TEST_PROD_WORKER_EXE 指向生产 worker。用结构化正例验证明确绑定会建立对应的关系。

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::{Sandbox, path_arg, write_file};
use serde_json::Value;

const PROXY_COOCCURRENCE: &str = r#"{
  "note": "【测试样本·虚拟数据】",
  "routes": [
    {"system_name": "潮桥摆渡", "listener": "10.23.17.41"},
    {"system_name": "青汀港务", "listener": "10.23.17.41"},
    {"proxy_pass": "10.23.17.51"}
  ]
}"#;
const PROXY_BOUND: &str = r#"{
  "note": "【测试样本·虚拟数据】",
  "routes": [
    {"system_name": "潮桥摆渡", "listener": "10.23.17.41", "location": "/booking/", "proxy_pass": "10.23.17.51"},
    {"system_name": "青汀港务", "listener": "10.23.17.41", "location": "/dispatch/", "proxy_pass": "http://10.23.17.52:8443/backend"}
  ]
}"#;

const MERCHANT_COOCCURRENCE: &str = "; 【测试样本·虚拟数据】\n[system_a]\nsystem_name=潮桥摆渡\n\
    [system_b]\nsystem_name=青汀港务\n[wechatpay]\nmch_id=0000000123\n\
    [review]\nmch_id=0000000432\n";
const MERCHANT_FERRY: &str =
    "; 【测试样本·虚拟数据】\n[wechatpay]\nsystem_name=潮桥摆渡\nmch_id=0000000123\n";
const MERCHANT_HARBOR: &str =
    "; 【测试样本·虚拟数据】\n[wechatpay]\nsystem_name=青汀港务\nmch_id=0000000123\n";

// 两个 v1 签名 APK 的二进制清单含不同包名。PKCS#7 由同一虚构证书签署，甲包
// 另外附一张没有参与签名的证书。清单标签与 ZIP 注释带虚构数据标记。
const FERRY_APK: &[u8] = include_bytes!("fixtures/ers_006/ferry-alpha.apk");
const HARBOR_APK: &[u8] = include_bytes!("fixtures/ers_006/harbor-beta.apk");

fn sandbox(tag: &str) -> Option<Sandbox> {
    let worker = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE")
        .map(PathBuf::from)
        .filter(|path| path.is_file());
    let Some(worker) = worker else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return None;
    };
    let sandbox = Sandbox::with_worker(tag, &worker);
    sandbox.init();
    Some(sandbox)
}

fn items(result: &Value) -> &[Value] {
    result["items"].as_array().expect("需要完整的查询结果")
}

fn import(sandbox: &Sandbox, name: &str, content: &[u8]) -> String {
    let path = write_file(&sandbox.src(), name, content);
    let result = sandbox.json_data(&["import", "--no-ocr", &path_arg(&path)]);
    assert_eq!(result["parse"]["done"], 1, "夹具必须由真实 worker 解析");
    result["items"][0]["document_id"]
        .as_str()
        .expect("导入必须产生文档")
        .into()
}

fn entity_ids(sandbox: &Sandbox, kind: &str, doc: Option<&str>) -> BTreeSet<String> {
    let mut args = vec!["entity", "list", "--type", kind];
    if let Some(doc) = doc {
        args.extend(["--doc", doc]);
    }
    items(&sandbox.json_data(&args))
        .iter()
        .map(|item| item["id"].as_str().expect("需要实体 ID").to_string())
        .collect()
}

fn register_soft_entities(sandbox: &Sandbox, doc: &str, kind: &str, expected: usize) {
    // M1 的无锚软实体通过公开命令从真实提及登记，保留原文档证据。
    let result = sandbox.json_data(&["mention", "list", "--doc", doc, "--entity-type", kind]);
    assert_eq!(items(&result).len(), expected, "每个业务对象都要有提及");
    for item in items(&result) {
        let mention = item["id"].as_str().expect("需要提及 ID");
        let created = sandbox.json_data(&["entity", "create", mention]);
        assert_eq!(
            created["canonical_entity_ids"].as_array().map(Vec::len),
            Some(1)
        );
    }
}

fn one_entity(sandbox: &Sandbox, kind: &str, doc: Option<&str>) -> String {
    let ids = entity_ids(sandbox, kind, doc);
    assert_eq!(ids.len(), 1, "应只有一个 {kind} 实体");
    ids.into_iter().next().unwrap()
}

fn relations(sandbox: &Sandbox, kinds: &[&str]) -> Value {
    let mut args = vec!["relation", "list"];
    for kind in kinds {
        args.extend(["--type", kind]);
    }
    sandbox.json_data(&args)
}

fn assert_each_links_to(sandbox: &Sandbox, kind: &str, from: &BTreeSet<String>, to: &str) {
    let result = relations(sandbox, &[kind]);
    let edges = items(&result);
    assert_eq!(edges.len(), from.len(), "每个对象应有一条 {kind} 关系");
    let sources: BTreeSet<_> = edges
        .iter()
        .map(|edge| edge["from"]["id"].as_str())
        .collect();
    assert!(from.iter().all(|id| sources.contains(&Some(id.as_str()))));
    assert!(edges.iter().all(|edge| edge["to"]["id"] == to));
}

#[test]
fn ers_006_shared_proxy_cooccurrence_does_not_link_or_merge() {
    let Some(sandbox) = sandbox("shared-proxy") else {
        return;
    };
    let doc = import(&sandbox, "catalog.json", PROXY_COOCCURRENCE.as_bytes());
    register_soft_entities(&sandbox, &doc, "business_system", 2);
    assert_eq!(entity_ids(&sandbox, "business_system", None).len(), 2);
    assert_eq!(entity_ids(&sandbox, "ip", Some(&doc)).len(), 2);
    let edges = relations(
        &sandbox,
        &[
            "has_endpoint",
            "has_service",
            "has_path",
            "maps_to",
            "co_occurs",
        ],
    );
    assert!(items(&edges).is_empty(), "共同出现的系统和入口不能产生关系");
}

#[test]
fn ers_006_explicit_proxy_routes_link_to_shared_ingress() {
    let Some(sandbox) = sandbox("explicit-proxy-routes") else {
        return;
    };
    let doc = import(&sandbox, "routes.json", PROXY_BOUND.as_bytes());
    register_soft_entities(&sandbox, &doc, "business_system", 2);
    let systems = entity_ids(&sandbox, "business_system", None);
    assert_eq!(systems.len(), 2);
    let ips = sandbox.json_data(&["entity", "list", "--doc", &doc, "--type", "ip"]);
    let ingress = items(&ips)
        .iter()
        .find(|ip| ip["normalized"] == "10.23.17.41")
        .and_then(|ip| ip["id"].as_str())
        .expect("需要可回指的反代入口实体");
    assert_each_links_to(&sandbox, "has_endpoint", &systems, ingress);
    let routes = relations(&sandbox, &["maps_to"]);
    assert_eq!(items(&routes).len(), 2, "两条显式路由各产生一条映射");
    let services = sandbox.json_data(&["entity", "list", "--doc", &doc, "--type", "service"]);
    let upstreams: BTreeSet<_> = items(&ips)
        .iter()
        .chain(items(&services))
        .filter(|endpoint| {
            matches!(
                endpoint["normalized"].as_str(),
                Some("10.23.17.51" | "10.23.17.52:8443/tcp")
            )
        })
        .map(|endpoint| endpoint["id"].as_str().expect("需要上游实体 ID"))
        .collect();
    let mapped: BTreeSet<_> = items(&routes)
        .iter()
        .map(|edge| edge["to"]["id"].as_str().expect("需要映射终点"))
        .collect();
    assert_eq!(upstreams.len(), 2);
    assert!(mapped == upstreams, "两条映射须回指各自的上游");
    for edge in items(&routes) {
        assert!(edge["from"]["id"] == ingress);
        let id = edge["id"].as_str().expect("需要关系 ID");
        let detail = sandbox.json_data(&["relation", "show", id]);
        assert!(detail["attributes"].as_array().is_some_and(|attributes| {
            attributes.iter().any(|attribute| {
                attribute["name"] == "kind" && attribute["value"] == "reverse_proxy"
            })
        }));
    }
}

fn shared_signer(sandbox: &Sandbox) -> (BTreeSet<String>, String) {
    let ferry = import(sandbox, "ferry-alpha.apk", FERRY_APK);
    let harbor = import(sandbox, "harbor-beta.apk", HARBOR_APK);
    for apk in [&ferry, &harbor] {
        one_entity(sandbox, "mobile_app", Some(apk));
        one_entity(sandbox, "app_id", Some(apk));
    }
    assert_eq!(entity_ids(sandbox, "app_id", None).len(), 2);
    let apps = entity_ids(sandbox, "mobile_app", None);
    assert_eq!(apps.len(), 2);
    let signer = one_entity(sandbox, "certificate", Some(&harbor));
    let ferry_certs = entity_ids(sandbox, "certificate", Some(&ferry));
    assert_eq!(ferry_certs.len(), 2, "甲包还带一张非签署证书");
    assert!(ferry_certs.contains(&signer), "两包应共用同一签署证书");
    (apps, signer)
}

#[test]
fn ers_006_shared_apk_certificate_does_not_merge_or_link_bag_certificate() {
    let Some(sandbox) = sandbox("shared-apk-signer") else {
        return;
    };
    let (apps, signer) = shared_signer(&sandbox);
    let edges = relations(&sandbox, &["signed_by"]);
    for edge in items(&edges) {
        assert!(edge["to"]["id"] == signer, "证书包里的非签署证书不能建边");
        assert!(
            edge["from"]["id"]
                .as_str()
                .is_some_and(|id| apps.contains(id))
        );
    }
}

#[test]
fn ers_006_two_apks_link_to_their_explicit_shared_signer() {
    let Some(sandbox) = sandbox("explicit-apk-signer") else {
        return;
    };
    let (apps, signer) = shared_signer(&sandbox);
    assert_each_links_to(&sandbox, "signed_by", &apps, &signer);
}

#[test]
fn ers_006_merchant_cooccurrence_does_not_link_or_merge() {
    let Some(sandbox) = sandbox("shared-merchant") else {
        return;
    };
    let doc = import(
        &sandbox,
        "merchant-review.ini",
        MERCHANT_COOCCURRENCE.as_bytes(),
    );
    register_soft_entities(&sandbox, &doc, "business_system", 2);
    assert_eq!(entity_ids(&sandbox, "business_system", None).len(), 2);
    one_entity(&sandbox, "app_id", Some(&doc));
    let edges = relations(&sandbox, &["integrates_with", "co_occurs"]);
    assert!(items(&edges).is_empty(), "共同出现的系统和商户不能产生关系");
}

#[test]
fn ers_006_explicit_merchant_binding_links_two_systems() {
    let Some(sandbox) = sandbox("explicit-merchant-binding") else {
        return;
    };
    let ferry = import(&sandbox, "ferry-pay.ini", MERCHANT_FERRY.as_bytes());
    let harbor = import(&sandbox, "harbor-pay.ini", MERCHANT_HARBOR.as_bytes());
    for doc in [&ferry, &harbor] {
        register_soft_entities(&sandbox, doc, "business_system", 1);
    }
    let systems = entity_ids(&sandbox, "business_system", None);
    assert_eq!(systems.len(), 2);
    let merchant = one_entity(&sandbox, "app_id", Some(&ferry));
    assert!(one_entity(&sandbox, "app_id", Some(&harbor)) == merchant);
    assert_each_links_to(&sandbox, "integrates_with", &systems, &merchant);
}
