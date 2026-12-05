//! 没有访问控制的卷的判定（Windows；docs/specs/sandbox.md 第 3.8 节）。
//!
//! 分工：本文件只做“列出要检查的根”与“按自检结果下结论”，两头都是不起进程的函数；启动 `selfcheck` 进程、发 `probe`、
//! 收 `probe-result` 由 broker 做（`Dispatcher::prepare` 与 `super::trial_launch`）。接口在这里冻结：
//!
//! 1. broker 调 [`plan_roots`] 得到 [`RootPlan`]：产品位置所在卷的根（第一次自检）与其余的根（第二次自检）；
//! 2. 第一次自检：把 [`probe_list`]`(&plan.product)` 交给 `selfcheck`，结果交给 [`unprotected_locations`]；
//!    返回非空即规则 2（`location_unprotected`，只禁文件解析，不受最低等级影响）；自检本身失败按 `sandbox_unavailable`；
//! 3. 第二次自检：把 [`probe_list`]`(&plan.others)` 交给另一个 `selfcheck`，结果（超时或失败时为 `None`）交给
//!    [`exposed_volumes`]，得到只用来提醒的清单与没有答复的根数（规则 1）。
//!
//! 判定以沙箱里“实际打得开”为准；文件系统名与“支持持久访问控制”的标志只作辅助信息。Linux 不做这项检查（规则 6）：
//! [`plan_roots`] 在非 Windows 上返回空的计划，两次自检都不做。

use std::io;
use std::path::PathBuf;

use clairmap_contracts::system::{ProductLocation, VolumeCheck};
use clairmap_contracts::worker::RootAccess;

use super::{ProductPaths, UnprotectedLocation};

/// 根目录清单的上限（规范第 3.8 节，暂定）：两次自检合计。产品位置所在卷的根排在最前，不会被截掉。
pub(crate) const MAX_ROOTS: usize = 256;

/// 一个要检查的根目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlannedRoot {
    /// 根目录：盘符根、挂载路径、卷 GUID 路径或网络共享的根。
    pub(crate) root: PathBuf,
    /// 文件系统名（如 `FAT32`）；取不到为 `None`。只作辅助信息。
    pub(crate) file_system: Option<String>,
    /// 是否支持持久访问控制；取不到为 `None`。只作辅助信息。
    pub(crate) persistent_acls: Option<bool>,
    /// 位于这个卷上的产品位置与各自的路径；为空表示这是“另插着的卷”。
    pub(crate) locations: Vec<(ProductLocation, PathBuf)>,
}

/// 要检查的根目录，分成两次自检（规范第 3.8 节“分两次自检”）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RootPlan {
    /// 第一次自检：产品位置所在卷的根，去重（至多 4 项），每项的 `locations` 非空。
    pub(crate) product: Vec<PlannedRoot>,
    /// 第二次自检：其余的根，`locations` 为空。
    pub(crate) others: Vec<PlannedRoot>,
    /// 根目录超过 [`MAX_ROOTS`]，超出的部分没有列入（`doctor` 报 `SANDBOX_VOLUME_LIST_TRUNCATED`）。
    pub(crate) truncated: bool,
}

/// 列出要检查的根目录（规范第 3.8 节判定步骤 1）：每个盘符的根、每个卷的其他挂载路径（没有挂载路径的卷用卷 GUID 路径）、
/// 四处产品位置各自所在卷的根；去重，产品位置所在卷的根归入 `product`，其余归入 `others`，合计至多 [`MAX_ROOTS`] 项。
/// 只列出，不打开任何根目录，不等待断开的网络驱动器（平台层的 `volume_roots` 不查询网络驱动器的卷信息）。
///
/// - 非 Windows：返回空的计划（不做卷自检）。
/// - 产品位置还不存在（如 `doctor` 在 `init` 之前）：按最近的已存在上级取所在卷——之后建出来的目录就落在那个卷上；
///   路径里记的仍是产品位置本身。
/// - 产品位置所在的卷取不到（连上级都不存在、系统调用失败等）：`Err`，broker 按卷自检失败处理（`sandbox_unavailable`）。
///   错误只带错误种类，不含路径（SEC-006）。
/// - 列不出本机的卷（`volume_roots` 失败）：产品位置所在卷的根照常列入（文件系统名取不到），其余的根一个也没有列入，
///   按“超出的部分没有检查”置 `truncated`——只影响提醒，不让解析停下（规则 1 与取舍原则）。
pub(crate) fn plan_roots(paths: &ProductPaths<'_>) -> io::Result<RootPlan> {
    if !cfg!(windows) {
        return Ok(RootPlan::default());
    }
    let mut product = Vec::with_capacity(4);
    for (location, path) in product_locations(paths) {
        let existing =
            nearest_existing(path).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let root = clairmap_platform::sandbox::volume_root_of(existing)
            .map_err(|error| io::Error::from(error.kind()))?;
        product.push((location, path.to_path_buf(), root));
    }
    let (listed, listed_ok) = match clairmap_platform::sandbox::volume_roots() {
        Ok(listed) => (listed, true),
        Err(_) => (Vec::new(), false),
    };
    let mut plan = build_plan(&product, &listed, MAX_ROOTS);
    if !listed_ok {
        plan.truncated = true;
    }
    Ok(plan)
}

/// 四处产品位置，按 [`ProductLocation`] 的声明顺序（程序、运行时、数据、密钥）。
fn product_locations<'a>(paths: &ProductPaths<'a>) -> [(ProductLocation, &'a std::path::Path); 4] {
    [
        (ProductLocation::Program, paths.program_dir),
        (ProductLocation::Runtime, paths.runtime_dir),
        (ProductLocation::Data, paths.data_dir),
        (ProductLocation::Key, paths.key_dir),
    ]
}

/// 路径本身或最近的已存在上级（只看元数据，不跟随也不打开目录）；都不存在为 `None`。
fn nearest_existing(path: &std::path::Path) -> Option<&std::path::Path> {
    path.ancestors()
        .find(|candidate| !candidate.as_os_str().is_empty() && candidate.symlink_metadata().is_ok())
}

/// 根目录的比较键（Windows 的路径不分大小写）：去掉 `\\?\` 前缀（`\\?\UNC\服务器\共享` 还原成 `\\服务器\共享`；
/// 卷 GUID 路径 `\\?\Volume{…}` 保留原样），`/` 换成 `\`，尾部分隔符统一成恰好一个，再转小写。
fn root_key(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    let text = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\")
        && rest.as_bytes().get(1) == Some(&b':')
    {
        rest.to_string()
    } else {
        text
    };
    let trimmed = text.trim_end_matches('\\');
    format!("{trimmed}\\").to_lowercase()
}

/// 规划的纯逻辑（[`plan_roots`] 的两次系统调用之后）：`product` 是各产品位置、它的路径与所在卷的根，`listed` 是本机列出的卷根。
///
/// - 产品位置所在卷的根按位置的次序去重，每项带上落在它上面的全部位置；文件系统信息取自 `listed` 里同一个根（没有就是 `None`），
///   根的写法也以 `listed` 的为准；
/// - 其余的根按 `listed` 的次序去重；
/// - 合计超过 `max` 时截掉 `others` 的尾部并置 `truncated`；产品位置所在卷的根（至多 4 项）从不截掉。
fn build_plan(
    product: &[(ProductLocation, PathBuf, PathBuf)],
    listed: &[clairmap_platform::sandbox::VolumeRoot],
    max: usize,
) -> RootPlan {
    let info = |key: &str| listed.iter().find(|volume| root_key(&volume.path) == key);
    let mut plan = RootPlan::default();
    let mut product_keys: Vec<String> = Vec::new();
    for (location, path, root) in product {
        let key = root_key(root);
        if let Some(index) = product_keys.iter().position(|existing| *existing == key) {
            plan.product[index]
                .locations
                .push((*location, path.clone()));
            continue;
        }
        let volume = info(&key);
        plan.product.push(PlannedRoot {
            root: volume.map_or_else(|| root.clone(), |volume| volume.path.clone()),
            file_system: volume.and_then(|volume| volume.fs_name.value().cloned()),
            persistent_acls: volume.and_then(|volume| volume.persistent_acls.value().copied()),
            locations: vec![(*location, path.clone())],
        });
        product_keys.push(key);
    }
    let mut seen = product_keys;
    let room = max.saturating_sub(plan.product.len());
    for volume in listed {
        let key = root_key(&volume.path);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        if plan.others.len() == room {
            plan.truncated = true;
            break;
        }
        plan.others.push(PlannedRoot {
            root: volume.path.clone(),
            file_system: volume.fs_name.value().cloned(),
            persistent_acls: volume.persistent_acls.value().copied(),
            locations: Vec::new(),
        });
    }
    plan
}

/// 根目录给人看的写法：盘符的根写成 `E:`，其余（挂载路径、卷 GUID 路径、网络共享的根）原样。
fn root_label(root: &std::path::Path) -> String {
    let text = root.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    if trimmed.len() == 2
        && trimmed.as_bytes()[1] == b':'
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
    {
        trimmed.to_string()
    } else {
        text.into_owned()
    }
}

/// “哪块盘”：根目录加文件系统名，如 `E:（FAT32）`；文件系统名取不到时写“文件系统未知”。
fn volume_label(root: &std::path::Path, file_system: Option<&str>) -> String {
    format!(
        "{}（{}）",
        root_label(root),
        file_system.unwrap_or("文件系统未知")
    )
}

/// 另插着的、沙箱挡不住的卷的提醒（规范第 3.8 节规则 1“提醒”）：`doctor` 的 `SANDBOX_NOACL_VOLUME`、消费运行的一次性提示、
/// 结果数据里的提醒都用这一句。说清四件事：哪块盘（根与文件系统名）、风险、建议先弹出、解析照常。
/// 只含产品自己列出的根与文件系统名，不含资料路径与来自 worker 的字节。
pub(crate) fn exposed_volume_reminder(root: &std::path::Path, file_system: Option<&str>) -> String {
    format!(
        "{}没有访问控制，沙箱挡不住它：解析期间，被恶意文件攻破的解析进程能读写这块盘上的文件。建议解析前先弹出。解析照常进行。",
        volume_label(root, file_system)
    )
}

/// 第二次卷自检有根没有答复时的提醒（规范第 3.8 节“有卷未能检查”）：与 [`exposed_volume_reminder`] 同处使用。
pub(crate) fn unchecked_volumes_reminder(unchecked: u32) -> String {
    format!(
        "有 {unchecked} 个卷未能检查（如断开的网络驱动器）：它们若没有访问控制，沙箱同样挡不住解析进程读写其中的文件。解析照常进行。"
    )
}

/// 产品位置的名称。
pub(crate) fn location_name(location: ProductLocation) -> &'static str {
    match location {
        ProductLocation::Program => "程序目录",
        ProductLocation::Runtime => "运行时目录",
        ProductLocation::Data => "数据目录",
        ProductLocation::Key => "密钥目录",
    }
}

/// 一处产品位置在沙箱挡不住的卷上时，说明“文件解析不可用”的那一句（规范第 3.8 节“拒绝”）：`doctor` 的
/// `SANDBOX_LOCATION_NOACL` 用它作说明，解析被拒绝时的错误提示用 [`location_unprotected_refusal`]（同一套文字）。
pub(crate) fn unprotected_location_message(item: &UnprotectedLocation) -> String {
    let harm = match item.location {
        ProductLocation::Program | ProductLocation::Runtime => {
            "沙箱挡不住解析进程改写它，之后的每个解析任务都会受影响"
        }
        ProductLocation::Data => "沙箱挡不住解析进程删改其中的数据文件",
        ProductLocation::Key => "沙箱挡不住解析进程读到其中的主密钥",
    };
    format!(
        "这类卷（如 FAT32）不支持文件解析：{} {} 在 {}上，{harm}。文件解析不可用；导入、查询、导出等其他功能照常可用。",
        location_name(item.location),
        item.path.display(),
        volume_label(&item.volume_root, item.file_system.as_deref())
    )
}

/// 怎么挪（规范第 3.8 节“拒绝”）：`doctor` 的 `SANDBOX_LOCATION_NOACL` 的 `fix`，也进解析被拒绝时的错误提示。
/// 不给降低最低等级的办法（规则 4：降低最低等级也挽回不了）。
pub(crate) fn unprotected_location_fix(location: ProductLocation) -> &'static str {
    match location {
        ProductLocation::Program | ProductLocation::Runtime => {
            "把产品安装或解压到 NTFS 卷，从那里运行"
        }
        ProductLocation::Data => {
            "把整个数据目录复制到 NTFS 卷，再用 --data-dir 或 CLAIRMAP_DATA_DIR 指向新位置"
        }
        ProductLocation::Key => {
            "把密钥目录挪到 NTFS 卷，再用 --key-dir 或 CLAIRMAP_KEY_DIR 指向新位置"
        }
    }
}

/// 解析因产品位置在沙箱挡不住的卷上而被拒绝（`location_unprotected`，错误码 `SANDBOX_UNAVAILABLE`）时的提示：
/// 多处同时命中时逐项列出，每项是 [`unprotected_location_message`] 的说法加上 [`unprotected_location_fix`] 的挪法。
/// 命令层把 `ParseError::Unavailable` 转成错误提示时用（`abort.reason` 为 `location_unprotected` 时，传 `abort.unprotected`）。
/// 含路径：只进面向用户的提示，不进日志与审计。
#[cfg_attr(not(test), allow(dead_code, reason = "切片 4 的解析命令接线后使用"))]
pub(crate) fn location_unprotected_refusal(items: &[UnprotectedLocation]) -> String {
    let lines: Vec<String> = items
        .iter()
        .map(|item| {
            format!(
                "{} {} 在 {}上：{}。",
                location_name(item.location),
                item.path.display(),
                volume_label(&item.volume_root, item.file_system.as_deref()),
                unprotected_location_fix(item.location)
            )
        })
        .collect();
    format!(
        "这类卷（如 FAT32）不支持文件解析，沙箱挡不住解析进程改写这些位置：\n{}\n导入、查询、导出等其他功能照常可用。",
        lines.join("\n")
    )
}

/// 交给 `selfcheck` 的根目录清单（[`super::trial_launch`] 的 `probe_roots`），与 `roots` 等长、同序。
pub(crate) fn probe_list(roots: &[PlannedRoot]) -> Vec<PathBuf> {
    roots.iter().map(|root| root.root.clone()).collect()
}

/// 自检结果与清单的项数不符（规范第 3.8 节判定步骤 7：按卷自检失败处理）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResultMismatch;

/// 第一次自检的结论（规范第 3.8 节判定步骤 6、规则 2）：所在卷的根为 `opened` 的产品位置。返回空即产品位置都受保护。
/// `results` 必须与 `plan.product` 等长、同序，否则 [`ResultMismatch`]。
pub(crate) fn unprotected_locations(
    plan: &RootPlan,
    results: &[RootAccess],
) -> Result<Vec<UnprotectedLocation>, ResultMismatch> {
    if results.len() != plan.product.len() {
        return Err(ResultMismatch);
    }
    let mut found = Vec::new();
    for (root, access) in plan.product.iter().zip(results) {
        if *access != RootAccess::Opened {
            continue;
        }
        for (location, path) in &root.locations {
            found.push(UnprotectedLocation {
                location: *location,
                path: path.clone(),
                volume_root: root.root.clone(),
                file_system: root.file_system.clone(),
            });
        }
    }
    Ok(found)
}

/// 第二次自检的结论（规范第 3.8 节规则 1）：另插着的、沙箱挡不住的卷（只提醒），以及没有答复的根数。
///
/// `results` 为 `None`（自检超时、起不来）或项数不符时，全部根都算没有答复：解析照常，提醒里说明“有卷未能检查”。
/// 单项为 [`RootAccess::Error`] 的也计入没有答复的根数。
pub(crate) fn exposed_volumes(
    plan: &RootPlan,
    results: Option<&[RootAccess]>,
) -> (Vec<VolumeCheck>, u32) {
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let Some(results) = results.filter(|results| results.len() == plan.others.len()) else {
        return (Vec::new(), count(plan.others.len()));
    };
    let mut exposed = Vec::new();
    let mut unchecked = 0usize;
    for (root, access) in plan.others.iter().zip(results) {
        match access {
            RootAccess::Opened => exposed.push(VolumeCheck {
                root: root.root.to_string_lossy().into_owned(),
                file_system: root.file_system.clone(),
                persistent_acls: root.persistent_acls,
                access: *access,
                locations: Vec::new(),
            }),
            RootAccess::Error => unchecked += 1,
            RootAccess::Denied | RootAccess::Absent => {}
        }
    }
    (exposed, count(unchecked))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn root(path: &str, fs: &str, locations: &[(ProductLocation, &str)]) -> PlannedRoot {
        PlannedRoot {
            root: PathBuf::from(path),
            file_system: Some(fs.to_owned()),
            persistent_acls: Some(fs == "NTFS"),
            locations: locations
                .iter()
                .map(|(location, path)| (*location, PathBuf::from(path)))
                .collect(),
        }
    }

    fn plan() -> RootPlan {
        RootPlan {
            product: vec![
                root(
                    "C:\\",
                    "NTFS",
                    &[
                        (ProductLocation::Program, "C:\\app"),
                        (ProductLocation::Runtime, "C:\\app\\rt"),
                    ],
                ),
                root(
                    "E:\\",
                    "FAT32",
                    &[
                        (ProductLocation::Data, "E:\\data"),
                        (ProductLocation::Key, "E:\\keys"),
                    ],
                ),
            ],
            others: vec![
                root("D:\\", "UDF", &[]),
                root("F:\\", "FAT32", &[]),
                root("Z:\\", "NTFS", &[]),
            ],
            truncated: false,
        }
    }

    // REQ: SBX-001
    #[test]
    fn sbx_001_product_locations_on_an_opened_root_are_unprotected() {
        let plan = plan();
        let none = unprotected_locations(&plan, &[RootAccess::Denied, RootAccess::Absent]);
        assert_eq!(none, Ok(Vec::new()));
        let hit = unprotected_locations(&plan, &[RootAccess::Denied, RootAccess::Opened])
            .expect("项数相符");
        assert_eq!(hit.len(), 2);
        assert_eq!(hit[0].location, ProductLocation::Data);
        assert_eq!(hit[0].path, Path::new("E:\\data"));
        assert_eq!(hit[0].volume_root, Path::new("E:\\"));
        assert_eq!(hit[0].file_system.as_deref(), Some("FAT32"));
        assert_eq!(hit[1].location, ProductLocation::Key);
        // 判定只看“打得开”：NTFS 的根打得开同样算。
        let ntfs = unprotected_locations(&plan, &[RootAccess::Opened, RootAccess::Denied])
            .expect("项数相符");
        assert_eq!(ntfs.len(), 2);
        assert_eq!(ntfs[0].location, ProductLocation::Program);
        // 项数不符：卷自检失败，不当作“都受保护”。
        assert_eq!(
            unprotected_locations(&plan, &[RootAccess::Denied]),
            Err(ResultMismatch)
        );
        assert_eq!(unprotected_locations(&plan, &[]), Err(ResultMismatch));
    }

    // REQ: SBX-001
    #[test]
    fn sbx_001_other_volumes_only_produce_a_reminder_and_never_fail() {
        let plan = plan();
        let (exposed, unchecked) = exposed_volumes(
            &plan,
            Some(&[RootAccess::Denied, RootAccess::Opened, RootAccess::Error]),
        );
        assert_eq!(unchecked, 1);
        assert_eq!(exposed.len(), 1);
        assert_eq!(exposed[0].root, "F:\\");
        assert_eq!(exposed[0].file_system.as_deref(), Some("FAT32"));
        assert_eq!(exposed[0].persistent_acls, Some(false));
        assert!(exposed[0].locations.is_empty());
        // 自检没有答复、或项数不符：全部算没检查，不报暴露的卷。
        assert_eq!(exposed_volumes(&plan, None), (Vec::new(), 3));
        assert_eq!(
            exposed_volumes(&plan, Some(&[RootAccess::Opened])),
            (Vec::new(), 3)
        );
        assert_eq!(exposed_volumes(&RootPlan::default(), None), (Vec::new(), 0));
    }

    // REQ: SBX-001
    #[test]
    fn sbx_001_probe_list_keeps_the_order_and_linux_plans_nothing() {
        let plan = plan();
        let paths = |roots: &[&str]| roots.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(probe_list(&plan.product), paths(&["C:\\", "E:\\"]));
        assert_eq!(probe_list(&plan.others), paths(&["D:\\", "F:\\", "Z:\\"]));
        assert!(probe_list(&[]).is_empty());
        // 非 Windows 不做卷自检（规则 6）：计划为空，两次自检都不做。Windows 上的真实规划见下面的纯逻辑测试。
        if !cfg!(windows) {
            let dir = Path::new("/nonexistent/x");
            let paths = ProductPaths {
                program_dir: dir,
                runtime_dir: dir,
                data_dir: dir,
                key_dir: dir,
            };
            assert_eq!(plan_roots(&paths).expect("非 Windows"), RootPlan::default());
        }
    }

    /// Windows 上真实地规划一次（只列出，不打开任何根目录）：四处位置都在临时目录的卷上（其中两处还不存在，按最近的
    /// 已存在上级取卷），合成一项、带四处位置；这个卷不再出现在 `others` 里。
    // REQ: SBX-001
    #[cfg(windows)]
    #[test]
    fn sbx_001_the_real_plan_puts_all_locations_on_the_temp_volume_once() {
        let temp = tempfile::TempDir::new().expect("临时目录");
        let missing = temp.path().join("not-yet").join("data");
        let paths = ProductPaths {
            program_dir: temp.path(),
            runtime_dir: temp.path(),
            data_dir: &missing,
            key_dir: &missing,
        };
        let plan = plan_roots(&paths).expect("规划");
        assert_eq!(plan.product.len(), 1, "{plan:?}");
        assert_eq!(plan.product[0].locations.len(), 4);
        assert_eq!(plan.product[0].locations[2].1, missing);
        let key = root_key(&plan.product[0].root);
        assert!(
            plan.others.iter().all(|root| root_key(&root.root) != key),
            "{plan:?}"
        );
        assert!(plan.product.len() + plan.others.len() <= MAX_ROOTS);
    }

    fn listed(path: &str, fs: Option<&str>) -> clairmap_platform::sandbox::VolumeRoot {
        use clairmap_platform::sandbox::Observed;
        clairmap_platform::sandbox::VolumeRoot {
            path: PathBuf::from(path),
            fs_name: fs.map_or(Observed::Unreadable, |fs| Observed::Value(fs.to_string())),
            persistent_acls: fs.map_or(Observed::Unreadable, |fs| Observed::Value(fs == "NTFS")),
        }
    }

    fn located(
        location: ProductLocation,
        path: &str,
        root: &str,
    ) -> (ProductLocation, PathBuf, PathBuf) {
        (location, PathBuf::from(path), PathBuf::from(root))
    }

    /// 产品位置所在卷的根去重并归入 `product`，每项带上落在它上面的位置；比较不分大小写、尾部分隔符统一；
    /// 文件系统信息与根的写法取自列出的卷；其余的根按列出的次序去重归入 `others`。
    // REQ: SBX-001
    #[test]
    fn sbx_001_the_plan_dedupes_case_insensitively_and_splits_product_roots_from_the_rest() {
        let product = [
            located(ProductLocation::Program, r"C:\app", "c:"),
            located(ProductLocation::Runtime, r"C:\app", r"C:\\"),
            located(ProductLocation::Data, r"E:\data", r"\\?\E:\"),
            located(
                ProductLocation::Key,
                r"\\srv\share\keys",
                r"\\?\UNC\srv\share\",
            ),
        ];
        let listed = [
            listed(r"C:\", Some("NTFS")),
            listed(r"D:\", Some("UDF")),
            listed(r"e:\", Some("FAT32")),
            listed(r"d:", Some("UDF")),
            listed(r"\\?\Volume{1234}\", None),
            listed(r"C:\mnt\usb\", Some("exFAT")),
        ];
        let plan = build_plan(&product, &listed, MAX_ROOTS);
        assert!(!plan.truncated);
        let roots: Vec<&Path> = plan
            .product
            .iter()
            .map(|root| root.root.as_path())
            .collect();
        assert_eq!(
            roots,
            [
                Path::new(r"C:\"),
                Path::new(r"e:\"),
                Path::new(r"\\?\UNC\srv\share\")
            ]
        );
        assert_eq!(
            plan.product[0].locations,
            [
                (ProductLocation::Program, PathBuf::from(r"C:\app")),
                (ProductLocation::Runtime, PathBuf::from(r"C:\app")),
            ]
        );
        assert_eq!(plan.product[0].file_system.as_deref(), Some("NTFS"));
        assert_eq!(plan.product[0].persistent_acls, Some(true));
        assert_eq!(plan.product[1].file_system.as_deref(), Some("FAT32"));
        assert_eq!(plan.product[1].locations[0].0, ProductLocation::Data);
        // 网络共享的根不在列出的卷里：照样列入，文件系统信息取不到。
        assert_eq!(plan.product[2].file_system, None);
        assert_eq!(plan.product[2].locations[0].0, ProductLocation::Key);
        let others: Vec<&Path> = plan.others.iter().map(|root| root.root.as_path()).collect();
        assert_eq!(
            others,
            [
                Path::new(r"D:\"),
                Path::new(r"\\?\Volume{1234}\"),
                Path::new(r"C:\mnt\usb\")
            ]
        );
        assert!(plan.others.iter().all(|root| root.locations.is_empty()));
        assert_eq!(plan.others[1].file_system, None);
        assert_eq!(plan.others[2].file_system.as_deref(), Some("exFAT"));
    }

    /// 合计超过上限时只截 `others` 的尾部并置 `truncated`；产品位置所在卷的根从不截掉。
    // REQ: SBX-001
    #[test]
    fn sbx_001_the_plan_truncates_only_the_other_roots() {
        let product = [
            located(ProductLocation::Program, r"C:\app", r"C:\"),
            located(ProductLocation::Runtime, r"C:\app", r"C:\"),
            located(ProductLocation::Data, r"Q:\data", r"Q:\"),
            located(ProductLocation::Key, r"Q:\keys", r"Q:\"),
        ];
        let many: Vec<_> = (0..300)
            .map(|index| listed(&format!(r"C:\mnt\v{index}\"), Some("NTFS")))
            .collect();
        let plan = build_plan(&product, &many, MAX_ROOTS);
        assert_eq!(plan.product.len(), 2);
        assert_eq!(plan.product.len() + plan.others.len(), MAX_ROOTS);
        assert!(plan.truncated);
        assert_eq!(plan.others[0].root, PathBuf::from(r"C:\mnt\v0\"));
        // 产品位置的根不在列出的卷里（Q: 没有列出）也不会被截掉；正好放得下时不置 truncated。
        let exact = build_plan(&product, &many[..MAX_ROOTS - 2], MAX_ROOTS);
        assert!(!exact.truncated);
        assert_eq!(exact.others.len(), MAX_ROOTS - 2);
        let tiny = build_plan(&product, &many, 1);
        assert_eq!(tiny.product.len(), 2, "产品位置的根从不截掉");
        assert!(tiny.others.is_empty() && tiny.truncated);
        // 没有别的卷：不截断。
        let alone = build_plan(&product, &[], MAX_ROOTS);
        assert!(alone.others.is_empty() && !alone.truncated);
    }

    #[test]
    fn sbx_001_root_keys_ignore_case_prefixes_and_trailing_separators() {
        for (a, b) in [
            (r"C:\", "c:"),
            (r"C:\\", "C:/"),
            (r"\\?\C:\", r"c:\"),
            (r"\\?\UNC\Srv\Share\", r"\\srv\share"),
            (r"C:\Mnt\USB", r"c:\mnt\usb\"),
        ] {
            assert_eq!(root_key(Path::new(a)), root_key(Path::new(b)), "{a} {b}");
        }
        assert_ne!(root_key(Path::new(r"C:\")), root_key(Path::new(r"D:\")));
        assert_eq!(
            root_key(Path::new(r"\\?\Volume{AB}\")),
            r"\\?\volume{ab}\".to_string()
        );
    }

    /// 另插着的卷的提醒说清四件事：哪块盘（盘符或挂载路径，以及文件系统名）、风险、建议先弹出、解析照常（规范第 3.8 节）。
    // REQ: SBX-001
    #[test]
    fn sbx_001_the_exposed_volume_reminder_names_the_volume_the_risk_and_the_advice() {
        let text = exposed_volume_reminder(Path::new(r"E:\"), Some("FAT32"));
        assert_eq!(
            text,
            "E:（FAT32）没有访问控制，沙箱挡不住它：解析期间，被恶意文件攻破的解析进程能读写这块盘上的文件。建议解析前先弹出。解析照常进行。"
        );
        let mounted = exposed_volume_reminder(Path::new(r"C:\mnt\usb\"), None);
        assert!(
            mounted.starts_with(r"C:\mnt\usb\（文件系统未知）"),
            "{mounted}"
        );
        let unchecked = unchecked_volumes_reminder(2);
        assert!(unchecked.contains("2 个卷未能检查") && unchecked.contains("解析照常"));
    }

    /// 产品位置在挡不住的卷上：说明“这类卷不支持文件解析”、哪处位置（名称、路径、盘符与文件系统）、其余功能照常；
    /// 挪法按位置给，不提降低最低等级（规范第 3.8 节“拒绝”与规则 4）。
    // REQ: SBX-001
    #[test]
    fn sbx_001_unprotected_location_texts_say_where_and_how_to_move() {
        let data = UnprotectedLocation {
            location: ProductLocation::Data,
            path: PathBuf::from(r"E:\clairmap-data"),
            volume_root: PathBuf::from(r"E:\"),
            file_system: Some("FAT32".to_string()),
        };
        let message = unprotected_location_message(&data);
        for part in [
            "这类卷（如 FAT32）不支持文件解析",
            r"数据目录 E:\clairmap-data 在 E:（FAT32）上",
            "文件解析不可用",
            "其他功能照常可用",
        ] {
            assert!(message.contains(part), "{part}：{message}");
        }
        let key = UnprotectedLocation {
            location: ProductLocation::Key,
            path: PathBuf::from(r"E:\keys"),
            ..data.clone()
        };
        assert!(unprotected_location_message(&key).contains("主密钥"));
        assert!(unprotected_location_fix(ProductLocation::Data).contains("CLAIRMAP_DATA_DIR"));
        assert!(unprotected_location_fix(ProductLocation::Key).contains("--key-dir"));
        assert!(unprotected_location_fix(ProductLocation::Runtime).contains("NTFS"));
        let refusal = location_unprotected_refusal(&[data, key]);
        assert!(
            refusal.contains(r"数据目录 E:\clairmap-data")
                && refusal.contains(r"密钥目录 E:\keys")
                && refusal.contains("--data-dir")
                && refusal.contains("CLAIRMAP_KEY_DIR"),
            "{refusal}"
        );
        for text in [&refusal, &message] {
            assert!(
                !text.contains("min_level") && !text.contains("最低等级"),
                "{text}"
            );
        }
    }
}
