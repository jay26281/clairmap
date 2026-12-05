//! 只经公开的 `Engine` 接口检查导入与项目生命周期的衔接（SEC-011、SEC-006；设计第 11 节、第 13 节）。
//!
//! 与核心里的单元测试不同，这里是外部使用者（CLI、MCP、GUI、本地 API）能看到的全部：`Engine::run_command`、
//! `Engine::with_progress` 与命令的 JSON 参数和结果；拿不到任何内部类型（`ProjectSession`、`Vault`、数据库）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};

use clairmap_contracts::cli::ErrorCode;
use clairmap_core::{CommandError, Engine, PathOverrides};
use serde_json::{Value, json};
use tempfile::TempDir;

/// 一个测试用的环境：临时目录里的密钥目录、数据目录与资料目录。
struct Env {
    dir: TempDir,
}

impl Env {
    fn new() -> Self {
        Self {
            dir: tempfile::Builder::new()
                .prefix("clairmap-core-public-api-")
                .tempdir()
                .expect("创建临时目录"),
        }
    }

    fn keys(&self) -> PathBuf {
        self.dir.path().join("keys")
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn src(&self) -> PathBuf {
        self.dir.path().join("src")
    }

    fn engine(&self) -> Engine {
        Engine::with_overrides(PathOverrides {
            key_dir: Some(self.keys()),
            data_dir: Some(self.data()),
        })
    }
}

fn write(root: &Path, rel: &str, body: &[u8]) -> PathBuf {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
    fs::write(&path, body).expect("写文件");
    path
}

fn run_ok(engine: &Engine, name: &str, params: Value) -> Value {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|error| panic!("{name} 应成功：{}", error.message));
    assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
    reply.data
}

fn run_err(engine: &Engine, name: &str, params: Value) -> CommandError {
    match engine.run_command(name, params) {
        Err(error) => error,
        Ok(reply) => panic!("{name} 应失败：{:?}", reply.data),
    }
}

/// 新建一个项目，返回它的 ID。
fn create_project(engine: &Engine) -> String {
    let created = run_ok(
        engine,
        "project.create",
        json!({ "company_name": "公开接口测试有限公司", "short_name": "接口测试" }),
    );
    created["id"].as_str().expect("项目 ID").to_string()
}

/// 目录下全部文件（递归）。
fn all_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => out.extend(all_files(&path)),
            Ok(kind) if kind.is_file() => out.push(path),
            _ => {}
        }
    }
    out
}

fn bytes_contain(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn sec_011_deleting_a_project_after_an_import_removes_its_directory_objects_and_key() {
    let env = Env::new();
    let engine = env.engine();
    let project = create_project(&engine);
    let project_dir = env.data().join("projects").join(&project);

    // 导入：一个小文件、一个超过 4 MiB 的大文件（两遍读取的路径）、一个重复内容。
    let marker = "SEC011-PLAINTEXT-MARKER-5e2f9a71";
    write(&env.src(), "小.txt", format!("{marker} 小文件").as_bytes());
    write(
        &env.src(),
        "副本.txt",
        format!("{marker} 小文件").as_bytes(),
    );
    let mut big = Vec::new();
    while big.len() < 5 * 1024 * 1024 {
        big.extend_from_slice(format!("{marker} 大文件的一行\n").as_bytes());
    }
    write(&env.src(), "大.bin", &big);
    let report = run_ok(
        &engine,
        "import",
        json!({ "paths": [env.src().display().to_string()], "recursive": true, "project": project }),
    );
    assert_eq!(report["counts"]["imported"], 2, "{}", report["counts"]);
    assert_eq!(report["counts"]["duplicate"], 1);

    // 删除之前：项目目录、项目密钥、项目库与加密对象都在盘上。
    assert!(project_dir.join("project.key").is_file());
    assert!(project_dir.join("project.db").is_file());
    let objects_before = all_files(&project_dir.join("objects")).len();
    assert_eq!(objects_before, 2, "两个不同的内容各一个对象");
    let key_bytes = fs::read(project_dir.join("project.key")).expect("读项目密钥文件");

    // 删除：先销毁项目密钥，再删除全部对象与数据库，写入全局删除记录。
    let deleted = run_ok(
        &engine,
        "project.delete",
        json!({ "project": project, "yes": true }),
    );
    assert_eq!(deleted["project_id"], project.as_str());
    assert_eq!(deleted["objects"], 2, "删除记录里的对象数：{deleted}");

    assert!(!project_dir.exists(), "项目目录整个不存在");
    assert!(
        !all_files(&env.data()).iter().any(|file| file
            .components()
            .any(|part| part.as_os_str() == project.as_str())),
        "数据目录里没有任何文件还在这个项目的目录名之下"
    );
    // 数据目录的其余文件（全局库、客户端记录）里没有项目密钥文件的内容，也没有任何明文。
    for file in all_files(&env.data())
        .into_iter()
        .chain(all_files(&env.keys()))
    {
        let bytes = fs::read(&file).unwrap_or_default();
        assert!(
            !bytes_contain(&bytes, marker.as_bytes()),
            "{} 里不得有明文",
            file.display()
        );
        assert!(
            !bytes_contain(&bytes, &key_bytes),
            "{} 里不得留有项目密钥文件的内容",
            file.display()
        );
    }

    // 全局删除记录里有这个项目；之后对它的任何读写命令都找不到项目。
    let listing = run_ok(&engine, "project.list", json!({ "destroyed": true }));
    let destroyed = listing["destroyed"].as_array().expect("销毁记录");
    assert!(
        destroyed
            .iter()
            .any(|entry| entry["project_id"] == project.as_str())
    );
    for (name, params) in [
        ("doc.list", json!({ "project": project })),
        ("batch.list", json!({ "project": project })),
        (
            "import",
            json!({ "paths": [env.src().display().to_string()], "project": project }),
        ),
    ] {
        let error = run_err(&engine, name, params);
        assert_eq!(error.code, ErrorCode::NotFound, "{name}：{}", error.message);
    }
    assert!(
        !project_dir.exists(),
        "被拒绝的命令不得把项目目录重新建出来"
    );
}

#[test]
fn sec_011_a_project_with_a_running_import_cannot_be_deleted_or_archived_until_it_ends() {
    let env = Env::new();
    // 进度回调是同步调用的：第一个事件（Scanning）时导入已经登记为存活的长操作，回调在这里等主线程发话，
    // 让“导入正在运行”的窗口变得确定，不靠时间碰运气。
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (resume_tx, resume_rx) = mpsc::channel::<()>();
    let resume_rx = Mutex::new(resume_rx);
    let announced = AtomicBool::new(false);
    let engine = Arc::new(env.engine().with_progress(move |_event| {
        if !announced.swap(true, Ordering::SeqCst) {
            started_tx.send(()).expect("通知主线程");
            resume_rx
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .recv()
                .expect("等主线程放行");
        }
    }));
    let project = create_project(&engine);
    write(&env.src(), "资料.txt", "正文".as_bytes());
    let paths = json!([env.src().display().to_string()]);

    let importer = {
        let engine = Arc::clone(&engine);
        let project = project.clone();
        std::thread::spawn(move || {
            engine.run_command(
                "import",
                json!({ "paths": paths, "recursive": true, "project": project }),
            )
        })
    };
    started_rx.recv().expect("导入已开始");

    // 导入还在运行：删除与归档都被拒（CONFLICT），项目原封不动。
    let delete = run_err(
        &engine,
        "project.delete",
        json!({ "project": project, "yes": true }),
    );
    assert_eq!(delete.code, ErrorCode::Conflict, "{}", delete.message);
    let archive = run_err(&engine, "project.archive", json!({ "project": project }));
    assert_eq!(archive.code, ErrorCode::Conflict, "{}", archive.message);
    assert!(env.data().join("projects").join(&project).is_dir());

    resume_tx.send(()).expect("放行导入");
    let reply = importer.join().expect("导入线程").expect("导入应成功");
    assert!(reply.error.is_none(), "{:?}", reply.error);
    assert_eq!(reply.data["counts"]["imported"], 1);

    // 导入结束之后：同一个项目可以删除。
    run_ok(
        &engine,
        "project.delete",
        json!({ "project": project, "yes": true }),
    );
    assert!(!env.data().join("projects").join(&project).exists());
}
