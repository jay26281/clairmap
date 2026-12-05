//! 位置分析的集成测试（PLT-007、PLT-011）：用真实文件系统与真实系统调用，但不依赖本机装了 OneDrive。
//! 判定逻辑与注入环境的各种重合、云同步情形见 `src/location.rs` 的单元测试。

mod common;

use std::ffi::OsString;
use std::path::Path;

use clairmap_platform::location::{Probes, analyze_locations, cloud_roots_from_env};
use clairmap_platform::{analyze_system_locations, code};
use common::Scratch;

fn codes(findings: &[clairmap_platform::Finding]) -> Vec<&'static str> {
    findings.iter().map(|finding| finding.code).collect()
}

// REQ: PLT-007
#[test]
fn plt_007_real_directories_overlap_is_found_through_the_filesystem() {
    let scratch = Scratch::new("overlap");
    let data = scratch.path().join("data");
    let keys = data.join("keys");
    std::fs::create_dir_all(&keys).expect("建目录");

    let found = analyze_system_locations(&keys, &data)
        .into_iter()
        .filter(|finding| {
            finding.code.starts_with("KEY_DIR") || finding.code.starts_with("DATA_DIR")
        })
        .collect::<Vec<_>>();
    assert_eq!(codes(&found), ["KEY_DIR_IN_DATA_DIR"], "{found:?}");

    // 目录尚未创建（doctor 检查默认路径时的常态）也能判断。
    let future_keys = data.join("future").join("keys");
    let found = analyze_system_locations(&future_keys, &data);
    assert!(codes(&found).contains(&"KEY_DIR_IN_DATA_DIR"), "{found:?}");

    // 分离的两个目录：没有重合发现。
    let other = scratch.path().join("elsewhere");
    let found = analyze_system_locations(&other, &data);
    assert!(
        !found
            .iter()
            .any(|finding| finding.code.starts_with("KEY_DIR")
                || finding.code.starts_with("DATA_DIR")),
        "{found:?}"
    );
}

#[test]
fn plt_007_dot_dot_segments_and_relative_paths_are_normalized() {
    let scratch = Scratch::new("dotdot");
    let data = scratch.path().join("data");
    std::fs::create_dir_all(&data).expect("建目录");
    let sneaky = data.join("sub").join("..").join("..").join("data");
    let found = analyze_system_locations(&sneaky, &data);
    assert!(
        codes(&found).contains(&"KEY_DIR_SAME_AS_DATA_DIR"),
        "含 .. 的路径应规范化后判为同一目录：{found:?}"
    );
}

#[test]
fn plt_007_injected_probes_work_with_real_paths_and_report_which_dir_is_synced() {
    let scratch = Scratch::new("probes");
    let sync_root = scratch.path().join("sync-root");
    let keys = sync_root.join("keys");
    let data = scratch.path().join("local-data");
    std::fs::create_dir_all(&keys).expect("建目录");
    std::fs::create_dir_all(&data).expect("建目录");

    let root_value: OsString = sync_root.clone().into_os_string();
    let env = move |name: &str| (name == "OneDrive").then(|| root_value.clone());
    let roots = cloud_roots_from_env(&env);
    assert_eq!(roots.len(), 1);

    let none = |_: &Path| None;
    let found = analyze_locations(
        &keys,
        &data,
        &Probes {
            env: &env,
            cloud_api: &none,
        },
    );
    let cloud: Vec<_> = found
        .iter()
        .filter(|finding| finding.code == code::CLOUD_SYNC_SUSPECTED)
        .collect();
    assert_eq!(cloud.len(), 1, "{found:?}");
    assert_eq!(cloud[0].path.as_deref(), Some(keys.as_path()));
    assert!(
        cloud[0].message.starts_with("密钥目录"),
        "{}",
        cloud[0].message
    );
}

#[cfg(windows)]
mod windows {
    use clairmap_platform::win;

    use super::*;

    #[test]
    fn plt_007_cloud_api_answers_for_missing_paths_like_their_existing_ancestor() {
        // 不依赖本机是否装了 OneDrive：未创建的目录应与其最近的已存在祖先得到同样的答案。
        let scratch = Scratch::new("cf");
        let missing = scratch.path().join("not").join("created").join("yet");
        assert_eq!(
            win::cloud_sync_provider(scratch.path()),
            win::cloud_sync_provider(&missing)
        );
    }

    #[test]
    fn plt_007_real_environment_onedrive_roots_are_recognized_when_present() {
        // 本机若配置了 OneDrive，其下的路径必须被识别（疑似或已确认）；没有配置则只确认读取逻辑能运行。
        let env = |name: &str| std::env::var_os(name);
        let roots = cloud_roots_from_env(&env);
        println!("本机 OneDrive 相关环境变量 = {roots:?}");
        let data = Scratch::new("cloud-data");
        for (_, root, _) in roots {
            let found = analyze_system_locations(&root.join("keys"), data.path());
            assert!(
                found.iter().any(|finding| {
                    finding.code == code::CLOUD_SYNC_SUSPECTED
                        || finding.code == code::CLOUD_SYNC_CONFIRMED
                }),
                "{root:?}：{found:?}"
            );
        }
    }
}
