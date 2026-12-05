//! 候选口令的取用（ADR-0036 D63 第 1、2 点；sandbox.md 第 8.5 节）：口令随 `task.passwords` 在内存里交来，按下标取用；
//! worker 不解密容器以外的任何东西，也不回传口令本身——解析器把可用的那个的下标放进 `Outcome.password_index`，
//! 入口写 `done.password_index`。
//!
//! - 同一个口令在不同格式下的字节形式由各解析器自己给（ZIP 传统加密先 UTF-8 再 GB18030：`archive::codec`；7z 是 UTF-16LE；
//!   wxapkg 的候选是 AppID 本身，D70 第 6 点）。
//! - 口令是秘密：本模块的类型不实现 `Debug`，不记日志、不进错误信息；用完即弃，不写临时文件（红线 1、LOG-004）。

/// 一个任务的候选口令：`task.passwords` 的只读视图。没有候选时为空。
pub(crate) struct Candidates<'a> {
    values: &'a [String],
}

impl<'a> Candidates<'a> {
    /// 从任务取。`task.passwords` 为 `None`（非容器类、口令本为空）时是空视图。
    pub(crate) fn new(task: &'a clairmap_contracts::worker::Task) -> Self {
        Self {
            values: task.passwords.as_deref().unwrap_or(&[]),
        }
    }

    /// 按下标取一个候选（`done.password_index` 用的就是这个下标）。越界为 `None`。
    pub(crate) fn get(&self, index: u32) -> Option<&'a str> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.values.get(index))
            .map(String::as_str)
    }

    /// 逐项枚举（下标与值），按 `task.passwords` 的顺序；下标就是 `done.password_index` 用的那个。
    pub(crate) fn iter(&self) -> impl Iterator<Item = (u32, &'a str)> {
        self.values
            .iter()
            .enumerate()
            .map(|(index, value)| (index as u32, value.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clairmap_contracts::worker::Task;
    use serde_json::json;

    fn task(passwords: Option<&[&str]>) -> Task {
        serde_json::from_value(json!({
            "task_id": "01900000-0000-7000-8000-000000000000",
            "task_kind": "parse",
            "input_len": 4,
            "input_sha256": "00",
            "read_block": 4096,
            "limits": {
                "max_blocks": 1, "max_block_text": 1, "max_depth": 1, "max_string": 1,
                "max_child_refs": 1, "max_external_refs": 1, "max_output": 1, "output_stop": 1,
                "max_frame": 1, "max_read": 1, "read_quota": 1, "max_children": 1, "max_child_bytes": 1
            },
            "passwords": passwords
        }))
        .expect("任务")
    }

    // REQ: ING-009（候选口令按 `task.passwords` 的顺序枚举，下标即 `done.password_index`；没有候选时是空视图；调试输出里没有口令）
    #[test]
    fn ing_009_candidates_iterate_in_task_order_without_exposing_the_secret() {
        let with_two = task(Some(&["first", "second"]));
        let candidates = Candidates::new(&with_two);
        assert_eq!(
            candidates.iter().collect::<Vec<_>>(),
            [(0, "first"), (1, "second")]
        );
        assert_eq!(candidates.get(1), Some("second"));
        assert_eq!(candidates.get(2), None);
        // 没有候选口令的任务：空视图
        for empty in [task(None), task(Some(&[]))] {
            assert_eq!(Candidates::new(&empty).iter().count(), 0);
        }
        // 任务的调试输出里只有候选的个数，没有口令
        let with_secret = task(Some(&["口令"]));
        let text = format!("{with_secret:?}");
        assert!(!text.contains("口令"), "{text}");
        assert!(text.contains("passwords: Some(1)"), "{text}");
    }
}
