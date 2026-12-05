//! 密钥目录与数据目录在“不能限制访问”的位置上时给用户的提醒（SEC-002、SEC-014、PLT-007；ADR-0033 的补充，2026-12-02）。
//!
//! 用户 2026-12-02 决定：FAT32、exFAT、NFS、SMB 等位置上允许存放密钥，存放时提醒风险，由用户自己评估。
//! “不能限制访问”指平台层判为确知没有访问控制、或无法确认的文件系统（`clairmap_platform::AccessControl`）。
//!
//! 提醒的时机：
//! - 新建主密钥（`init` 与首次运行的自动初始化）、`key import` 安装主密钥时各提醒一次：stderr 的一次性提示（引擎的提示队列），
//!   `init` 报告与 `key import` 结果的 `warnings` 里各一条 `NO_ACL_SUPPORT`；
//! - `doctor` 持续给出警告级发现项（密钥目录还不存在时按最近的已存在上级预先判断）；数据目录在这类位置上时 `doctor` 另给一条；
//! - 其他命令不重复提醒。
//!
//! 文字只含路径、文件系统的类型名与固定的说明，不含任何密钥内容。说明分三点：是哪个目录、风险是什么、怎么消除。
//! “确知没有”与“无法确认”共用风险与消除的说法（“不能保证只有你能读”“可能读到”），类型那一句由平台层区分，
//! 不把无法确认的说成确定没有。

use std::path::Path;

use clairmap_contracts::system::LocationWarning;
use clairmap_platform::{AccessControl, code, local_volume_hint};

/// 判定本身失败（`statfs`、卷信息读不出）时按“无法确认”提醒：只有确认能限制访问才不提醒。
pub(crate) const UNDETERMINED: AccessControl = AccessControl::Unverifiable("无法识别的类型");

/// 路径所在文件系统的判定；判定失败时为 [`UNDETERMINED`]。路径须存在。
pub(crate) fn access_of(path: &Path) -> AccessControl {
    clairmap_platform::access_control(path).unwrap_or(UNDETERMINED)
}

/// 密钥目录不能限制访问时的说明：哪个目录、是什么位置、风险。`exists` 为假时是 `doctor` 在初始化之前的预先判断。
pub(crate) fn key_dir_message(key_dir: &Path, access: AccessControl, exists: bool) -> String {
    let (place, stored) = if exists {
        (
            format!("密钥目录 {} 所在的{}", key_dir.display(), access.describe()),
            "主密钥照常存放在这里",
        )
    } else {
        (
            format!(
                "密钥目录 {} 还没有建立；建立后，它所在的{}",
                key_dir.display(),
                access.describe()
            ),
            "在这里初始化时，主密钥会照常存放",
        )
    };
    format!(
        "{place}。{stored}，但不能保证只有你能读：这台电脑上的其他账户、拿到这块介质的人，\
         或能访问这个共享、挂载点的人，可能读到 master.key，而主密钥能解开全部数据。"
    )
}

/// 消除密钥目录风险的办法：换到本机能限制访问的磁盘上，各平台给出具体的位置。
pub(crate) fn key_dir_fix() -> String {
    format!(
        "如需消除这个风险：在{}上新建一个目录，把这个目录里的文件（master.key 等）移过去；以后运行时用 --key-dir \
         或环境变量 CLAIRMAP_KEY_DIR 指向新目录，并先运行一次 clairmap init，它会把新目录收紧为只有你能访问。",
        local_volume_hint()
    )
}

/// 数据目录不能限制访问时的说明（只在 `doctor` 里给出）。
pub(crate) fn data_dir_message(data_dir: &Path, access: AccessControl, exists: bool) -> String {
    let place = if exists {
        format!(
            "数据目录 {} 所在的{}",
            data_dir.display(),
            access.describe()
        )
    } else {
        format!(
            "数据目录 {} 还没有建立；建立后，它所在的{}",
            data_dir.display(),
            access.describe()
        )
    };
    format!(
        "{place}。数据目录里的内容是加密的，没有主密钥读不出；但不能保证只有你能改动：这台电脑上的其他账户、\
         拿到这块介质的人，或能访问这个共享、挂载点的人，可能改动或删除其中的文件，造成数据损坏或丢失。"
    )
}

/// 消除数据目录风险的办法。
pub(crate) fn data_dir_fix() -> String {
    format!(
        "如需消除这个风险：在没有 clairmap 命令运行时，把整个数据目录移到{}上，以后运行时用 --data-dir \
         或环境变量 CLAIRMAP_DATA_DIR 指向它。",
        local_volume_hint()
    )
}

/// 新建或导入主密钥之后的提醒（`init` 报告与 `key import` 结果的 `warnings`）：密钥目录能限制访问时为 `None`。
pub(crate) fn key_dir_warning(key_dir: &Path, access: AccessControl) -> Option<LocationWarning> {
    (!access.is_enforced()).then(|| LocationWarning {
        code: code::NO_ACL_SUPPORT.to_string(),
        message: format!(
            "{}{}",
            key_dir_message(key_dir, access, true),
            key_dir_fix()
        ),
    })
}

/// 同一条提醒写进引擎的提示队列（CLI 写 stderr）时的样子。
pub(crate) fn notice(warning: &LocationWarning) -> String {
    format!("风险提醒：{}", warning.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABSENT: AccessControl = AccessControl::Absent("vfat / msdos");
    const UNVERIFIABLE: AccessControl = AccessControl::Unverifiable("nfs");

    /// 提醒说清三点：是哪个目录、风险是什么、怎么消除；“无法确认”的不说成“没有”。
    // REQ: SEC-002
    #[test]
    fn sec_002_key_dir_warnings_name_the_dir_the_risk_and_the_way_out() {
        let dir = Path::new("F:\\clairmap-keys");
        assert!(key_dir_warning(dir, AccessControl::Enforced).is_none());
        for control in [ABSENT, UNVERIFIABLE] {
            let warning = key_dir_warning(dir, control).expect("不能限制访问时提醒");
            assert_eq!(warning.code, code::NO_ACL_SUPPORT);
            let text = &warning.message;
            for part in [
                "密钥目录 F:\\clairmap-keys",
                "主密钥照常存放在这里",
                "不能保证只有你能读",
                "master.key",
                "能解开全部数据",
                "如需消除这个风险",
                local_volume_hint(),
                "--key-dir",
                "CLAIRMAP_KEY_DIR",
                "clairmap init",
            ] {
                assert!(text.contains(part), "缺少“{part}”：{text}");
            }
            assert_eq!(notice(&warning), format!("风险提醒：{text}"));
        }
        let absent = key_dir_message(dir, ABSENT, true);
        assert!(
            absent.contains("没有访问控制") && !absent.contains("无法确认"),
            "{absent}"
        );
        let unverifiable = key_dir_message(dir, UNVERIFIABLE, true);
        assert!(
            unverifiable.contains("无法确认") && !unverifiable.contains("没有访问控制"),
            "无法确认的不能说成没有：{unverifiable}"
        );
        let ahead = key_dir_message(dir, ABSENT, false);
        assert!(
            ahead.contains("还没有建立") && ahead.contains("在这里初始化时"),
            "{ahead}"
        );
    }

    /// 数据目录的提醒针对数据目录：内容是加密的，但别人可以改动或删除；消除办法指向 `--data-dir`。
    // REQ: PLT-007
    #[test]
    fn plt_007_data_dir_warnings_say_the_data_is_encrypted_but_can_be_changed_by_others() {
        let dir = Path::new("/mnt/usb/clairmap-data");
        for control in [ABSENT, UNVERIFIABLE] {
            let text = format!("{}{}", data_dir_message(dir, control, true), data_dir_fix());
            for part in [
                "数据目录 /mnt/usb/clairmap-data",
                "加密",
                "改动或删除",
                "--data-dir",
                "CLAIRMAP_DATA_DIR",
            ] {
                assert!(text.contains(part), "缺少“{part}”：{text}");
            }
            assert!(!text.contains("master.key"), "{text}");
        }
        assert!(data_dir_message(dir, ABSENT, false).contains("还没有建立"));
    }

    /// 判定失败按“无法确认”提醒：只有确认能限制访问才不提醒。
    // REQ: SEC-002
    #[test]
    fn sec_002_a_failed_judgement_is_warned_about_as_unverifiable() {
        assert!(!UNDETERMINED.is_enforced());
        assert!(UNDETERMINED.describe().contains("无法确认"));
        assert!(key_dir_warning(Path::new("keys"), UNDETERMINED).is_some());
    }
}
