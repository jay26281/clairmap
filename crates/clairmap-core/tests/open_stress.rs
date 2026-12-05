//! 排查用的压力用例（缺省忽略）：反复走“全新环境 → `project.create`（慢路径初始化、新建 global.db）→ 再打开”的路径，
//! 用来复现偶发的“无法打开数据库 global.db：完整性检查失败”（切片 4 集成时 S、V 各见过一次，重跑不复现）。
//!
//! 只经公开的 `Engine` 接口，和 `ingest_public_api` 一样。打开序列里哪一步失败、SQLite 的结果码，由 `infra::db::open`
//! 在测试构建里打印（`--nocapture` 才看得到）。迭代数、线程数、再打开的次数取自环境变量 `STRESS_ITERS`、`STRESS_THREADS`、
//! `STRESS_REOPENS`（缺省 50、2、2）。跑法：
//!
//! ```text
//! STRESS_ITERS=100 STRESS_THREADS=4 cargo test -p clairmap-core --test open_stress -- --ignored --nocapture
//! ```
//!
//! 要在“磁盘写满”“内存吃紧”的条件下跑，把 `TMPDIR` 指向一个占满的小 tmpfs（私有挂载命名空间里挂一个，不改机器设置）
//! 或同时占用内存即可；磁盘写满时 `project.create` 报的是“数据库操作失败（代码 13）”，不是完整性检查失败。
use std::path::{Path, PathBuf};

use clairmap_core::{Engine, PathOverrides};
use serde_json::json;
use tempfile::TempDir;

fn env() -> (TempDir, PathBuf, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix("clairmap-stress-")
        .tempdir()
        .expect("创建临时目录");
    let keys = dir.path().join("keys");
    let data = dir.path().join("data");
    (dir, keys, data)
}

fn engine(keys: &Path, data: &Path) -> Engine {
    Engine::with_overrides(PathOverrides {
        key_dir: Some(keys.to_path_buf()),
        data_dir: Some(data.to_path_buf()),
    })
}

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

#[test]
#[ignore = "排查用的压力用例：只在复现 global.db 偶发打不开时带 --ignored 运行"]
fn fresh_init_and_reopen_many_times() {
    let iters = setting("STRESS_ITERS", 50);
    let threads = setting("STRESS_THREADS", 2);
    let reopens = setting("STRESS_REOPENS", 2);
    std::thread::scope(|scope| {
        for t in 0..threads {
            scope.spawn(move || {
                for i in 0..iters {
                    let (dir, keys, data) = env();
                    let reply = engine(&keys, &data)
                        .run_command(
                            "project.create",
                            json!({ "company_name": "排查有限公司", "short_name": "排查" }),
                        )
                        .unwrap_or_else(|error| {
                            panic!("[{t}.{i}] project.create 失败：{}", error.message)
                        });
                    assert!(reply.error.is_none(), "[{t}.{i}] {:?}", reply.error);
                    for r in 0..reopens {
                        let reply = engine(&keys, &data)
                            .run_command("project.list", json!({}))
                            .unwrap_or_else(|error| {
                                panic!("[{t}.{i}.{r}] project.list 失败：{}", error.message)
                            });
                        assert!(reply.error.is_none(), "[{t}.{i}.{r}] {:?}", reply.error);
                    }
                    // 释放顺序与测试里一样：引擎先于目录。
                    drop(engine(&keys, &data));
                    drop(dir);
                }
            });
        }
    });
    eprintln!("stress done: {threads} x {iters} x (1 + {reopens})");
}
