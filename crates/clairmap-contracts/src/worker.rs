//! 核心与沙箱 worker 之间的协议（SBX-001、SBX-006；规范 sandbox.md 第 8 节）。
//!
//! 传输：子进程的标准输入（核心 → worker）与标准输出（worker → 核心）各一根匿名管道。
//! 帧 = 长度（4 字节，小端，载荷字节数，不含帧头）‖ 类型（1 字节）‖ 载荷。
//! 控制帧的载荷是 UTF-8 JSON，按本模块的类型严格校验（一律拒绝未知字段）；数据帧的载荷是原始字节。
//!
//! worker 发来的一切都是不可信数据：
//! - 帧头的编解码是纯函数（[`FrameHeader::decode`]），先查长度再由调用方分配内存，任何输入都不 panic；
//! - 身份字段（文档的 SHA-256 与长度、解析器标识与版本）以核心的记录为准，帧里的值只做一致性核对（规范第 11.3 节）；
//! - 块不带 ID，`parent` 与外部引用的 `block` 写成块的到达序号，块 ID 由核心计算；
//! - 进尝试记录、审计与 `notices` 的只有枚举与有界整数，不收自由文本（规范第 13 节）。
//!
//! 携带明文内容的类型（[`WireBlock`]、[`IrBlocks`]、[`IrRefs`] 等）刻意不实现 `Debug`（LOG-004）；
//! [`Task`] 带候选口令，`Debug` 是手写的，只输出个数（SEC-006）。
//! 本模块只有数据结构与纯函数，不做任何 I/O。

use std::fmt;
use std::net::Ipv4Addr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

use crate::ir::{
    BlockKind, ChildRef, ExternalRefKind, HiddenReason, Locator, ParserInfo, QualityFlag,
    TextEncoding, TextOrigin,
};

/// 协议主版本，也是十二个 `worker.*` 契约的主版本（规范第 8.10 节；切片 7 起加了 `ocr-plan`、`ocr-cache`）。
pub const WORKER_PROTOCOL_VERSION: u32 = 1;

/// text worker 的固定启动选项。带此项才可传输结构字段。
pub const STRUCTURE_V1_ARG: &str = "structure-v1";

/// 单帧载荷上限：8 MiB（规范第 6.2 节）。读取方先检查长度不超过它再分配内存。
pub const MAX_FRAME_BYTES: u32 = 8 * 1024 * 1024;

/// 单次取数上限：1 MiB（规范第 6.2、8.6 节）。
pub const MAX_READ_BYTES: u32 = 1024 * 1024;

/// `task.format_hint` 的最大长度（规范第 8.5 节）。
pub const FORMAT_HINT_MAX_LEN: usize = 16;

/// `probe.roots` 的项数上限（暂定，规范第 3.8、8.5 节）。
pub const PROBE_MAX_ROOTS: usize = 256;

/// `probe.roots` 每项路径的上限，按 UTF-16 单元计（规范第 8.5 节）。
pub const PROBE_ROOT_MAX_UTF16: usize = 32_767;

/// 网络自检连接的固定地址：TEST-NET-1 的 `192.0.2.1` 端口 9（规范第 4.3 节；第七轮裁决 P3 定稿）。
///
/// 文档保留地址：过滤失效时连接也不会到达任何真实主机。地址写在这份共用的规则定义里，不由任务决定、不经命令行。
pub const NET_CHECK_TARGET: (Ipv4Addr, u16) = (Ipv4Addr::new(192, 0, 2, 1), 9);

/// 网络自检连接的等待上限（毫秒）；只在自检失败时才会等满（规范第 4.3 节）。
pub const NET_CHECK_TIMEOUT_MS: u32 = 1000;

// ---------------------------------------------------------------------------
// 帧头
// ---------------------------------------------------------------------------

/// 帧类型（规范第 8.3 节）。类型字节的取值一经发布不改。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum FrameKind {
    /// `hello`：worker → 核心，载荷 `worker.hello`。
    Hello = 0x01,
    /// `task`：核心 → worker，载荷 `worker.task`。
    Task = 0x02,
    /// `read`：worker → 核心，载荷 `worker.read`。
    Read = 0x03,
    /// 数据帧：双向，载荷是原始字节（取数的答复、子文件的内容）。
    Data = 0x04,
    /// `child`：worker → 核心，载荷 `worker.child`。
    Child = 0x05,
    /// `ir-head`：worker → 核心，载荷 `worker.ir-head`。
    IrHead = 0x06,
    /// `ir-blocks`：worker → 核心，载荷 `worker.ir-blocks`。
    IrBlocks = 0x07,
    /// `ir-refs`：worker → 核心，载荷 `worker.ir-refs`。
    IrRefs = 0x08,
    /// `done`：worker → 核心，载荷 `worker.done`。
    Done = 0x09,
    /// `probe`：核心 → worker，载荷 `worker.probe`；只发给 `selfcheck` 种类。
    Probe = 0x0A,
    /// `probe-result`：worker → 核心，载荷 `worker.probe-result`；只由 `selfcheck` 种类发。
    ProbeResult = 0x0B,
    /// `ocr-plan`：worker → 核心，载荷 `worker.ocr-plan`（ADR-0038 D86 第 1 点，切片 7 新增）：本任务要识别的图片清单。
    OcrPlan = 0x0C,
    /// `ocr-cache`：核心 → worker，载荷 `worker.ocr-cache`：对 `ocr-plan` 的答复（缓存命中的 OCR 行与新的时间预算）。
    OcrCache = 0x0D,
    /// `classified`：worker → 核心，载荷 `worker.classified`（ADR-0039 D92 第 2 点，切片 8 新增）：YARA 分类任务的结果，
    /// 只回命中规则的**下标**与编译错误的下标、错误代码、行号，不回任何自由文本。
    Classified = 0x0E,
}

/// 帧的方向（规范第 8.3 节）。方向不符的帧是协议违规。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameDirection {
    /// 只能由 worker 发给核心。
    WorkerToCore,
    /// 只能由核心发给 worker。
    CoreToWorker,
    /// 双向（只有数据帧）。
    Both,
}

impl FrameKind {
    /// 全部帧类型，按类型字节排序。
    pub const ALL: [FrameKind; 14] = [
        FrameKind::Hello,
        FrameKind::Task,
        FrameKind::Read,
        FrameKind::Data,
        FrameKind::Child,
        FrameKind::IrHead,
        FrameKind::IrBlocks,
        FrameKind::IrRefs,
        FrameKind::Done,
        FrameKind::Probe,
        FrameKind::ProbeResult,
        FrameKind::OcrPlan,
        FrameKind::OcrCache,
        FrameKind::Classified,
    ];

    /// 类型字节。
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// 由类型字节得到帧类型；未知的取值返回 `None`。
    pub const fn from_u8(byte: u8) -> Option<FrameKind> {
        match byte {
            0x01 => Some(FrameKind::Hello),
            0x02 => Some(FrameKind::Task),
            0x03 => Some(FrameKind::Read),
            0x04 => Some(FrameKind::Data),
            0x05 => Some(FrameKind::Child),
            0x06 => Some(FrameKind::IrHead),
            0x07 => Some(FrameKind::IrBlocks),
            0x08 => Some(FrameKind::IrRefs),
            0x09 => Some(FrameKind::Done),
            0x0A => Some(FrameKind::Probe),
            0x0B => Some(FrameKind::ProbeResult),
            0x0C => Some(FrameKind::OcrPlan),
            0x0D => Some(FrameKind::OcrCache),
            0x0E => Some(FrameKind::Classified),
            _ => None,
        }
    }

    /// 帧的方向。
    pub const fn direction(self) -> FrameDirection {
        match self {
            FrameKind::Task | FrameKind::Probe | FrameKind::OcrCache => {
                FrameDirection::CoreToWorker
            }
            FrameKind::Data => FrameDirection::Both,
            FrameKind::Hello
            | FrameKind::Read
            | FrameKind::Child
            | FrameKind::IrHead
            | FrameKind::IrBlocks
            | FrameKind::IrRefs
            | FrameKind::Done
            | FrameKind::ProbeResult
            | FrameKind::OcrPlan
            | FrameKind::Classified => FrameDirection::WorkerToCore,
        }
    }

    /// 控制帧载荷的契约名（`registry()` 里的登记名）；数据帧没有契约，返回 `None`。
    pub const fn contract(self) -> Option<&'static str> {
        match self {
            FrameKind::Hello => Some("worker.hello"),
            FrameKind::Task => Some("worker.task"),
            FrameKind::Read => Some("worker.read"),
            FrameKind::Data => None,
            FrameKind::Child => Some("worker.child"),
            FrameKind::IrHead => Some("worker.ir-head"),
            FrameKind::IrBlocks => Some("worker.ir-blocks"),
            FrameKind::IrRefs => Some("worker.ir-refs"),
            FrameKind::Done => Some("worker.done"),
            FrameKind::Probe => Some("worker.probe"),
            FrameKind::ProbeResult => Some("worker.probe-result"),
            FrameKind::OcrPlan => Some("worker.ocr-plan"),
            FrameKind::OcrCache => Some("worker.ocr-cache"),
            FrameKind::Classified => Some("worker.classified"),
        }
    }
}

/// 帧头：4 字节小端长度 + 1 字节类型（规范第 8.2、8.3 节）。纯数据，编解码不做 I/O。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameHeader {
    /// 帧类型。
    pub kind: FrameKind,
    /// 载荷字节数，不含帧头。
    pub len: u32,
}

/// 帧头不合格（规范第 8.9 节：都是 `protocol_violation`）。
///
/// 错误信息不含来自 worker 的任何字节（红线 1）：`UnknownKind` 里的类型字节只供程序判断，`Display` 不输出它。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameError {
    /// 长度为 0。
    ZeroLength,
    /// 长度超过调用方给的上限（且不论调用方给多少，都不超过 [`MAX_FRAME_BYTES`]）。
    TooLong,
    /// 未知的类型字节。
    UnknownKind(u8),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::ZeroLength => f.write_str("帧长度为 0"),
            FrameError::TooLong => f.write_str("帧长度超过上限"),
            FrameError::UnknownKind(_) => f.write_str("未知的帧类型"),
        }
    }
}

impl std::error::Error for FrameError {}

impl FrameHeader {
    /// 帧头的字节数。
    pub const LEN: usize = 5;

    /// 编码为 5 字节：长度（小端）‖ 类型。不检查长度，发送方自己保证 1 ≤ `len` ≤ 上限。
    pub fn encode(&self) -> [u8; Self::LEN] {
        let [a, b, c, d] = self.len.to_le_bytes();
        [a, b, c, d, self.kind.as_u8()]
    }

    /// 解码 5 字节帧头。依次检查：长度为 0、长度超过 `max_len`（实际上限取 `max_len` 与
    /// [`MAX_FRAME_BYTES`] 的较小者）、类型字节未知。任何输入都不 panic、不分配内存。
    pub fn decode(raw: [u8; Self::LEN], max_len: u32) -> Result<Self, FrameError> {
        let [a, b, c, d, kind] = raw;
        let len = u32::from_le_bytes([a, b, c, d]);
        if len == 0 {
            return Err(FrameError::ZeroLength);
        }
        if len > max_len.min(MAX_FRAME_BYTES) {
            return Err(FrameError::TooLong);
        }
        match FrameKind::from_u8(kind) {
            Some(kind) => Ok(FrameHeader { kind, len }),
            None => Err(FrameError::UnknownKind(kind)),
        }
    }
}

// ---------------------------------------------------------------------------
// worker 种类与 hello
// ---------------------------------------------------------------------------

/// worker 种类（规范第 7.1 节）。种类在构建时固定，不经配置增加；标识进尝试记录。
///
/// 序列化为小写标识：`selfcheck`、`text`、`container`；测试种类是 `test_` 开头的标识（见 [`TestKind`]）。
/// 处理任务的生产种类随切片 4 起逐个登记，只追加。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkerKind {
    /// 内置的自检种类：从不接触不可信输入，不接 `task`，只接 `probe`；用于 Windows 消费运行开始时的卷自检
    /// 与两个平台 `doctor` 的试启动（规范第 7.1 节）。
    Selfcheck,
    /// 非容器类的 Rust 种类（ADR-0035 D51；切片 5 起含义扩为“Rust 的非容器类种类”，ADR-0036 D60 第 2 点）：同一个可执行文件
    /// `clairmap-worker`，不可回传子文件（`max_children = 0`），可锁死，不关闭任何缓解策略。切片 4 的纯文本、日志、源代码、
    /// 结构化配置、csv / tsv、未识别格式的字符串兜底，加上切片 5 的 html、drawio、密钥与证书、运维连接配置、reg、evtx、
    /// mobileprovision 与“只识别不解析”的几类都由它处理。也是缺省种类（扩展名查不到登记时用它）。
    Text,
    /// 容器类的 Rust 种类（ADR-0036 D60 第 1 点，切片 5 新增）：同一个可执行文件 `clairmap-worker`，**可以回传子文件**
    /// （压缩包成员、邮件附件、嵌入对象与图片），可锁死，不关闭任何缓解策略。凡是可能回传子文件的格式都由它处理：
    /// zip、7z、rar、tar、gzip、bzip2、xz；xlsx、xlsm、xlsb、xls、et、ods；eml、msg、mht / mhtml；vsdx、ofd；
    /// 以及移动应用包（apk、aab、xapk / apks、ipa、hap、wxapkg，D70）。格式解密用的密码学 crate 只在这个种类的代码里
    /// （`kinds/container/`，D63 第 7 点）。
    Container,
    /// 图片种类（ADR-0037 D71，切片 6 新增）：同一个可执行文件 `clairmap-worker`，非容器类（`max_children = 0`），可锁死，
    /// 不关闭任何缓解策略。处理 png、jpg / jpeg、bmp、gif、tif / tiff、webp：解码、元数据、二维码与本地 OCR。单独成一个种类
    /// 是因为预加载 OCR 模型的代价与多线程推理，不是安全等级（D71 第 2 点）：OCR 模型在锁死之前从 `runtime` 子目录读入，
    /// 推理线程在锁死之后按 `task.ocr.threads` 建（D74）。
    Image,
    /// PDF 种类（ADR-0038 D81 第 2 点，切片 7 新增）：同一个可执行文件 `clairmap-worker`，**容器类**（附件与嵌入文件回传为
    /// `attachment` 子文件），可锁死，不关闭任何缓解策略。解析器 `clairmap.pdf`：文本层、属性、动作与外部引用（只识别）、
    /// 附件、表单域与口令。与 `image` 种类一样在锁死之前预加载 OCR 模型（扫描页与页面里的截图在本进程里识别，D85、D88
    /// 第 1 点），所以不并进 `container`（否则每个压缩包都要多读一遍模型）。
    Pdf,
    /// YARA 分类种类（ADR-0039 D92，切片 8 新增）：**非容器类**（`max_children = 0`），一份文档一个进程，对文档的原始字节跑 YARA；
    /// 只接 `classify` 任务，只回 `classified` 帧。引擎与缓解策略（落点 A 在 Windows 上关闭 `dynamic_code`、以 L2 运行、只提醒；
    /// 落点 B 与其他种类一样可锁死）见 ADR-0039 D92 第 3 点。步骤 0 只冻结接口：生产构建收到这个种类按“不支持的种类”拒绝。
    Yara,
    /// 只存在于测试构建里的种类（`clairmap-worker` 的 `test-kinds` 特性）：回显、大输出、子文件、改派、谎报、
    /// 各类敌意行为等。生产核心的种类登记里没有它们，所以从不启动；`hello.worker_kind` 必须等于核心启动的种类，
    /// 生产构建收到测试种类的 `hello` 也只会按种类不符拒绝。
    #[serde(untagged)]
    Test(TestKind),
}

impl WorkerKind {
    /// 种类标识，即序列化的文本（进尝试记录的 `worker_kind` 列）。
    pub fn as_str(&self) -> &str {
        match self {
            WorkerKind::Selfcheck => "selfcheck",
            WorkerKind::Text => "text",
            WorkerKind::Container => "container",
            WorkerKind::Image => "image",
            WorkerKind::Pdf => "pdf",
            WorkerKind::Yara => "yara",
            WorkerKind::Test(kind) => kind.as_str(),
        }
    }
}

/// 测试种类的标识：`test_` 开头，其后 1–59 个小写 ASCII 字母、数字或下划线（总长至多 64）。
///
/// 具体有哪些测试种类由 `clairmap-worker` 的 `test-kinds` 特性定，契约只约束标识的形状，
/// 以免每加一个测试种类都改契约与 Schema。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TestKind(String);

/// 测试种类标识的前缀。
pub const TEST_KIND_PREFIX: &str = "test_";

/// 测试种类标识的最大长度（含前缀）。
pub const TEST_KIND_MAX_LEN: usize = 64;

/// 测试种类标识不合格。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InvalidTestKind;

impl fmt::Display for InvalidTestKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("测试种类的标识应为 test_ 开头的小写字母、数字与下划线，总长至多 64")
    }
}

impl std::error::Error for InvalidTestKind {}

impl TestKind {
    /// 校验并构造。
    pub fn new(id: impl Into<String>) -> Result<Self, InvalidTestKind> {
        let id = id.into();
        let rest = id.strip_prefix(TEST_KIND_PREFIX).ok_or(InvalidTestKind)?;
        let shaped = !rest.is_empty()
            && id.len() <= TEST_KIND_MAX_LEN
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
        if shaped {
            Ok(TestKind(id))
        } else {
            Err(InvalidTestKind)
        }
    }

    /// 标识文本。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for TestKind {
    type Error = InvalidTestKind;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        TestKind::new(id)
    }
}

impl From<TestKind> for String {
    fn from(kind: TestKind) -> Self {
        kind.0
    }
}

impl JsonSchema for TestKind {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "TestKind".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "测试种类的标识：test_ 开头，只存在于测试构建里；生产核心从不启动。",
            "type": "string",
            "pattern": "^test_[a-z0-9_]{1,59}$"
        })
    }
}

/// worker 在锁死前自己施加的措施（`hello.self_applied`，规范第 8.5 节）。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SelfApplied {
    /// Landlock 文件规则（Linux）。
    Landlock,
    /// Landlock 网络规则（ABI 4 起；只记录的加固项，不计入 N）。
    LandlockNet,
    /// Landlock 作用域限制（ABI 6 起；只记录的加固项）。
    LandlockScope,
    /// 三层 seccomp 过滤器（Linux）。
    Seccomp,
    /// 不可转储（Linux `PR_SET_DUMPABLE` 0）。
    NoDump,
    /// Seatbelt（macOS，M2）。
    Seatbelt,
}

/// 网络自检的结果（`hello.net_check`，规范第 4.3、4.6 节）。自检不过时 worker 不发 `hello`，
/// 所以没有“通过以外”的取值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetCheck {
    /// Windows：直接向 AFD 要 TCP 端点即被拒（驱动拒绝）。
    AfdEndpointDenied,
    /// Windows：端点建成，连接 [`NET_CHECK_TARGET`] 时得到“拒绝访问”（依赖过滤平台）。
    AfdConnectDenied,
    /// Linux：`socket(AF_INET)` 与 `socket(AF_UNIX)` 都返回 EACCES（seccomp 的返回错误码层）。
    SocketDenied,
}

impl NetCheck {
    /// 核心据此记的 N 的依据（规范第 3.1 节）。
    pub const fn net_basis(self) -> NetBasis {
        match self {
            NetCheck::AfdEndpointDenied => NetBasis::Driver,
            NetCheck::AfdConnectDenied => NetBasis::Filter,
            NetCheck::SocketDenied => NetBasis::Seccomp,
        }
    }
}

/// N（网络隔离）的依据：审计、结果数据与 `doctor` 共用（规范第 3.1 节）。不影响等级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetBasis {
    /// Windows：建端点即被拒（强保证）。
    Driver,
    /// Windows：端点建得出来，连接被系统过滤平台拒绝（依赖过滤平台；Y1 认可为拿到 N）。
    Filter,
    /// Linux：只由 seccomp 保证；Landlock 的网络规则不计入（X1）。
    Seccomp,
}

/// `hello`：worker 锁死、自检通过后发出的第一帧（规范第 8.5 节）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    /// 协议主版本，必须等于 [`WORKER_PROTOCOL_VERSION`]。
    pub protocol: u32,
    /// 种类标识，必须等于核心启动的种类。
    pub worker_kind: WorkerKind,
    /// 语义化版本，必须等于随包版本。
    #[schemars(length(min = 1, max = 64))]
    pub worker_version: String,
    /// 是否已锁死；必须为 `true`。
    pub locked: bool,
    /// 自己施加的措施。
    #[schemars(length(max = 6))]
    pub self_applied: Vec<SelfApplied>,
    /// Landlock ABI；不是 Linux 或在 L1 时为 0。
    pub landlock_abi: u8,
    /// 网络自检的结果。
    pub net_check: NetCheck,
}

// ---------------------------------------------------------------------------
// task 与取数
// ---------------------------------------------------------------------------

/// 任务种类（与 `job_task.kind` 同名），必须是该 worker 种类支持的。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    /// 解析一份文档。
    Parse,
    /// 对一份文档的原始字节做 YARA 分类（ADR-0039 D92 第 2 点，切片 8 新增）；只发给 `yara` 种类。
    Classify,
}

/// 候选口令的个数上限（`task.passwords`，ADR-0036 D63 第 1 点；也是项目口令本的容量）。
pub const PASSWORD_CANDIDATES_MAX: usize = 32;

/// 单个候选口令的字节数上限（UTF-8）。
pub const PASSWORD_MAX_BYTES: usize = 256;

/// 候选口令是否合规：个数至多 [`PASSWORD_CANDIDATES_MAX`]，每个非空、至多 [`PASSWORD_MAX_BYTES`] 字节的合法 UTF-8。
/// 核心组装 `task` 时检查，worker 收到 `task` 时再检查一次（超限是 `args_invalid` 一类的协议违规，由核心记 `protocol_violation`）。
pub fn passwords_are_valid(passwords: &[String]) -> bool {
    passwords.len() <= PASSWORD_CANDIDATES_MAX
        && passwords.iter().all(|password| {
            let len = password.len();
            len > 0 && len <= PASSWORD_MAX_BYTES
        })
}

/// `task`：核心把一个任务交给空闲的 worker（规范第 8.5 节）。不给文件名与路径。
///
/// 手写 `Debug`：`passwords` 是口令，只输出个数，绝不输出内容（红线 1、LOG-004）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// 任务 ID（UUIDv7）。
    #[schemars(length(min = 1, max = 64))]
    pub task_id: String,
    /// 任务种类。
    pub task_kind: TaskKind,
    /// 输入的明文字节数，取自库里的记录。
    pub input_len: u64,
    /// 输入的 SHA-256（64 位小写十六进制），取自库里的记录，供 worker 自查。
    #[schemars(pattern(r"^[0-9a-f]{64}$"))]
    pub input_sha256: String,
    /// 声明的扩展名：小写 ASCII 字母与数字，至多 16 个字符；没有时不出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(pattern(r"^[a-z0-9]{1,16}$"))]
    pub format_hint: Option<String>,
    /// 对象的块大小，即取数的计费单位（字节）。
    #[schemars(range(min = 1))]
    pub read_block: u32,
    /// 本任务的限额。
    pub limits: TaskLimits,
    /// 候选口令（ADR-0036 D63 第 1 点，切片 5 新增的可选字段）：至多 [`PASSWORD_CANDIDATES_MAX`] 个，每个至多
    /// [`PASSWORD_MAX_BYTES`] 字节的 UTF-8（Schema 的长度按字符计，核心另按字节检查）。只发给容器类种类、且本项目的口令本
    /// 非空时才有；worker 认出加密后逐个试（ZIP 传统加密对每个候选先试 UTF-8 字节、再试 GB18030 字节），可用的那个在
    /// `done.password_index` 里报下标，**不回传口令本身**。口令只经这一帧在内存里交给 worker：不进日志、错误信息、审计细节、
    /// 尝试记录与临时文件；发送方序列化后的缓冲在写完后清零（实现方的义务，规范第 8.5 节）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 32), inner(length(min = 1, max = 256)))]
    pub passwords: Option<Vec<String>>,
    /// OCR 的设置（ADR-0037 D74、D75、D77，切片 6 新增的可选字段）：只发给 `image` 种类。没有时不做 OCR。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr: Option<OcrSettings>,
    /// YARA 分类任务的规则源码清单（ADR-0039 D92 第 2 点，切片 8 新增的可选字段）：只发给 `yara` 种类、且 `task_kind` 为 `classify`。
    /// 没有时不做分类。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yara: Option<YaraTask>,
}

/// `task.yara`：本次启用的 YARA 规则源码清单（ADR-0039 D92 第 2 点）。
///
/// 规则源码是“半可信的配置”（D91 第 3 点）：核心只查大小与形状（[`yara_task_is_valid`]），编译与匹配都在 worker 里。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct YaraTask {
    /// 本次 YARA 规则集的摘要（64 位小写十六进制）；`ext_doc_state.yara_digest` 记它，换规则只重跑分类。
    #[schemars(pattern(r"^[0-9a-f]{64}$"))]
    pub ruleset_digest: String,
    /// 规则源码，按下标排列（下标从 0 起、连续）。
    #[schemars(length(max = 4096))]
    pub sources: Vec<YaraSource>,
    /// 只编译、不扫描（`rule check` / `rule import` 的编译检查）；编译错误照样经 `classified` 帧回传。
    #[serde(default)]
    pub compile_only: bool,
}

/// YARA 规则源码清单里的一项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct YaraSource {
    /// 下标（从 0 起）；命中与编译错误都按它映射回规则。
    pub index: u32,
    /// 规则源码（单条至多 [`YARA_SOURCE_MAX_BYTES`] 字节）。每条源码编译进自己的命名空间。
    pub source: String,
}

/// `task.yara.sources` 的项数上限。
pub const YARA_SOURCES_MAX: usize = 4096;
/// 单条 YARA 源码的字节数上限。
pub const YARA_SOURCE_MAX_BYTES: usize = 65_536;
/// 全部 YARA 源码的合计字节数上限（4 MiB）。
pub const YARA_TOTAL_MAX_BYTES: usize = 4 << 20;

/// `task.yara` 是否合规：摘要为 64 位小写十六进制；源码至多 [`YARA_SOURCES_MAX`] 条、单条至多 [`YARA_SOURCE_MAX_BYTES`] 字节、
/// 合计至多 [`YARA_TOTAL_MAX_BYTES`] 字节；下标唯一且从 0 起连续。核心组装 `task` 时检查，worker 收到 `task` 时再检查一次。
pub fn yara_task_is_valid(task: &YaraTask) -> bool {
    let digest_ok = task.ruleset_digest.len() == 64
        && task
            .ruleset_digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if !digest_ok || task.sources.len() > YARA_SOURCES_MAX {
        return false;
    }
    let mut total = 0usize;
    for (position, item) in task.sources.iter().enumerate() {
        if item.index != position as u32 || item.source.len() > YARA_SOURCE_MAX_BYTES {
            return false;
        }
        total = total.saturating_add(item.source.len());
    }
    total <= YARA_TOTAL_MAX_BYTES
}

/// `task` 帧里给 `task.yara` 之外的字段留的字节数：任务 ID、输入摘要、限额等（分类任务不带口令与 OCR 设置），
/// 实际不到 1 KiB，留足余量。
pub const YARA_TASK_FRAME_RESERVE: usize = 64 * 1024;

/// `task.yara` 序列化（JSON）之后放得进一个 `task` 帧：序列化后的字节数加 [`YARA_TASK_FRAME_RESERVE`] 不超过
/// [`MAX_FRAME_BYTES`]。[`yara_task_is_valid`] 只按源码的原始字节数限 4 MiB，而 JSON 转义会让源码变长（引号、反斜杠 2 倍，
/// 控制字符 `\u00XX` 6 倍），合规的清单序列化后仍可能超过单帧上限。核心组装 `task` 时与 [`yara_task_is_valid`] 一起检查；
/// 不合规时不发任务（规则检查报 `yara_too_large`）。只数字节，不分配序列化的缓冲。
pub fn yara_task_fits_frame(task: &YaraTask) -> bool {
    /// 只数写进来的字节数。
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(buf.len());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    if serde_json::to_writer(&mut counter, task).is_err() {
        return false;
    }
    counter.0.saturating_add(YARA_TASK_FRAME_RESERVE) <= MAX_FRAME_BYTES as usize
}

/// `classified`：worker → 核心，YARA 分类任务的结果（ADR-0039 D92 第 2 点）。
///
/// 只回命中规则的**下标**与编译错误的下标、错误代码、行号，不回任何自由文本；标签由核心按规则包里该规则声明的 `tags` 生成，
/// 不读 YARA 源码里的 tag。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Classified {
    /// 命中的规则下标（`task.yara.sources[].index`），升序、去重。
    #[schemars(length(max = 4096))]
    pub hits: Vec<u32>,
    /// 编译错误。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<YaraCompileError>,
}

/// 一条 YARA 编译错误：下标、错误代码、行号。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct YaraCompileError {
    /// 出错的源码下标（`task.yara.sources[].index`）。
    pub index: u32,
    /// 错误代码。
    pub code: YaraErrorCode,
    /// 在该条源码里的行号（从 1 起）；取不到时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// YARA 编译错误的代码（不回自由文本）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum YaraErrorCode {
    /// 语法错误。
    Syntax,
    /// 引用了未定义的标识符。
    UnknownIdentifier,
    /// `import` 了模块（M1 只开 YARA 语言本身，任何模块都按编译错误处理）或 `include`（会读文件）。
    ModuleNotAllowed,
    /// 规则过于复杂（超过引擎的限制）。
    TooComplex,
    /// 引擎不支持的构造。
    Unsupported,
    /// 其他错误。
    Other,
}

/// `task.ocr`：本任务的 OCR 设置（ADR-0037，切片 6）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OcrSettings {
    /// 是否做 OCR（`ocr.enabled` 与 `--no-ocr`，D77 第 2 点）。为假时图片照常解析（尺寸、元数据、二维码），图片块记
    /// `ocr = skipped_disabled`，文档带质量标记 `ocr_skipped`。
    pub enabled: bool,
    /// 推理线程数（D74 第 2 点）：核心按 `max(1, 逻辑核数 ÷ worker 数)` 算、或取 `ocr.threads`，至多 [`OCR_THREADS_MAX`]。
    /// worker 在锁死之后、处理本任务时按它建线程池。
    #[schemars(range(min = 1, max = 16))]
    pub threads: u32,
    /// 本任务的时间预算（毫秒，D75 第 3 点）：核心给的看门狗时限减去余量。worker 从收到 `task` 起计时，快到预算时停止
    /// 识别剩下的帧 / 页（记 `ocr = skipped_budget` 与 `partial_failure`），已识别的照常回传。
    #[schemars(range(min = 1))]
    pub budget_ms: u64,
}

/// `task.ocr.threads` 的上限。
pub const OCR_THREADS_MAX: u32 = 16;

impl fmt::Debug for Task {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Task")
            .field("task_id", &self.task_id)
            .field("task_kind", &self.task_kind)
            .field("input_len", &self.input_len)
            .field("input_sha256", &self.input_sha256)
            .field("format_hint", &self.format_hint)
            .field("read_block", &self.read_block)
            .field("limits", &self.limits)
            // 口令只报个数（`None` 与 `Some(0)` 的区别也保留），内容不进任何输出。
            .field("passwords", &self.passwords.as_ref().map(Vec::len))
            .field("ocr", &self.ocr)
            // YARA 规则源码只报条数。
            .field(
                "yara",
                &self
                    .yara
                    .as_ref()
                    .map(|task| (task.sources.len(), task.compile_only)),
            )
            .finish()
    }
}

/// `task.limits`：本任务的限额（规范第 8.5 节的十三项；取值见第 6.2 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskLimits {
    /// IR 块数上限。
    pub max_blocks: u32,
    /// 单块文本上限（字节）。
    pub max_block_text: u32,
    /// 嵌套深度上限。
    pub max_depth: u32,
    /// 非正文字符串上限（字节）。
    pub max_string: u32,
    /// 子文件引用数上限。
    pub max_child_refs: u32,
    /// 外部引用数上限。
    pub max_external_refs: u32,
    /// 帧层累计输出上限（字节，含全部控制帧与 IR 帧的载荷，不含子文件的数据帧）。
    pub max_output: u64,
    /// 内容层停止线（字节，`max_output` 的 90%）：写到这里就停止输出并标 `truncated`。
    pub output_stop: u64,
    /// 单帧载荷上限（字节），不超过 [`MAX_FRAME_BYTES`]。
    #[schemars(range(min = 1, max = 8_388_608))]
    pub max_frame: u32,
    /// 单次取数上限（字节），不超过 [`MAX_READ_BYTES`]。
    #[schemars(range(min = 1, max = 1_048_576))]
    pub max_read: u32,
    /// 取数配额（字节，按解密块计）。
    pub read_quota: u64,
    /// 本任务还可回传的子文件数；非容器类种类为 0。
    pub max_children: u32,
    /// 本任务还可回传的子文件字节，按整棵树的剩余额度算。
    pub max_child_bytes: u64,
}

/// `read`：worker 取一段输入（规范第 8.5、8.6 节）。核心答复一个恰好 `len` 字节的数据帧。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadRequest {
    /// 起点（字节）。
    pub offset: u64,
    /// 长度：1 至 1 MiB；`offset + len` 不超过 `task.input_len`（核心用不溢出的加法检查）。
    #[schemars(range(min = 1, max = 1_048_576))]
    pub len: u32,
}

/// `child`：声明一个子文件，其后的数据帧合计恰好 `size` 字节（规范第 8.5、8.7 节）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChildHeader {
    /// 本任务内从 0 起连续编号。
    pub index: u32,
    /// 子文件字节数。
    pub size: u64,
    /// 子文件的 SHA-256，64 位小写十六进制。**可选**（ADR-0036 D65 第 2 点，切片 5 起）：流式解出的大成员发送前算不出来，
    /// 这时不带，核心边收数据帧边算、收完后按重算的哈希转存为对象；带了时核心仍重算并比对。无论这里带不带，
    /// `ir-refs.children` 里对应引用的 `sha256` 照常必填（worker 边发边算），核心拿它与重算值比对，不符是协议违规。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(pattern(r"^[0-9a-f]{64}$"))]
    pub sha256: Option<String>,
}

// ---------------------------------------------------------------------------
// IR 的三种帧
// ---------------------------------------------------------------------------

/// `ir-head`：文档头（规范第 8.5 节）。不含 `declared_extension`（核心填写）、`quality`（在 `done` 里）、块与引用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IrHead {
    /// IR 主版本，当前为 1。
    pub ir_version: u32,
    /// 文档的 SHA-256；必须等于库里的记录。
    #[schemars(pattern(r"^[0-9a-f]{64}$"))]
    pub sha256: String,
    /// 文档字节数；必须等于库里的记录。
    pub size: u64,
    /// 格式识别结果。
    pub format: IrHeadFormat,
    /// 解析器；必须是核心登记里该种类的某个解析器及其版本。
    pub parser: ParserInfo,
}

/// `ir-head.format`：`ir.document` 的 `format` 去掉由核心填写的 `declared_extension`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IrHeadFormat {
    /// 按魔数与结构识别出的格式，如 `docx`、`pdf`、`unknown`。
    #[schemars(length(min = 1, max = 64))]
    pub detected: String,
    /// 扩展名与识别结果是否不符。
    pub extension_mismatch: bool,
    /// 文本类文档的字符编码（ING-010）；二进制没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<TextEncoding>,
    /// Markdown 表格读法的提示，与正文截断统计独立。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown_tables: Option<crate::parse_cmd::MarkdownTableNotice>,
}

/// `ir-blocks`：一批块（规范第 8.5 节）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IrBlocks {
    /// 本批第一块的到达序号，必须等于此前已收到的块数。
    pub first: u32,
    /// 块，按到达顺序。
    pub blocks: Vec<WireBlock>,
}

/// 帧里的块：`ir.document` 的块去掉 `id`，`parent` 写成先到块的到达序号（从 0 起）。块 ID 由核心计算（规范第 11.3 节）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WireBlock {
    /// 块类型及其属性。
    pub kind: BlockKind,
    /// 块的纯文本；表格容器没有文本。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// 定位信息。
    #[serde(default)]
    pub locator: Locator,
    /// 父块的到达序号；只能指向到达序号更小的块。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u32>,
    /// 隐藏原因；缺省表示可见。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<HiddenReason>,
    /// 文本来源。
    #[serde(default)]
    pub origin: TextOrigin,
    /// OCR 置信度，0–1。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.0, max = 1.0))]
    pub confidence: Option<f32>,
}

/// `ir-refs`：一批子文件引用与外部引用（规范第 8.5 节）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IrRefs {
    /// 子文件引用；全部批次合起来按顺序与 `child` 帧一一对应（哈希与长度相同）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ChildRef>,
    /// 外部引用：只记录，绝不访问（PRS-005）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_refs: Vec<WireExternalRef>,
}

/// 帧里的外部引用：`ir.document` 的外部引用把 `block_id` 换成块的到达序号 `block`。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WireExternalRef {
    /// 引用类型。
    pub kind: ExternalRefKind,
    /// 引用目标（URL、UNC 路径等），原样记录。
    pub target: String,
    /// 出现该引用的块的到达序号；只能指向已收到的块。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<u32>,
}

// ---------------------------------------------------------------------------
// OCR 计划与缓存（ADR-0038 D86，切片 7 新增）
// ---------------------------------------------------------------------------

/// `ocr-plan` 的项数上限：与 PDF 的页数上限相同（D85 第 5 点）。
pub const OCR_PLAN_MAX_ITEMS: usize = 10_000;

/// `ocr-cache` 里单项命中的行数上限：与单图 OCR 的行数上限相同。
pub const OCR_CACHE_MAX_LINES: usize = 2_000;

/// `ocr-plan`：worker 在开始识别之前报出本任务要识别的图片（规范第 8.5 节，ADR-0038 D86 第 1 点）。一个任务至多发一次，
/// 在 `working` 或 `emitting` 里、首个 `ir-refs` 之前；发了之后在收到 `ocr-cache` 之前不得再发任何帧（子状态 `planning`）。
/// 只有 OCR 打开（`task.ocr.enabled`）且模型可用时才发；清单里只有真要识别的图（小图标、重复的帧不在其中）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OcrPlan {
    /// 要识别的图片，按识别顺序；1 至 [`OCR_PLAN_MAX_ITEMS`] 项。
    #[schemars(length(min = 1, max = 10_000))]
    pub items: Vec<OcrPlanItem>,
}

/// `ocr-plan` 的一项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OcrPlanItem {
    /// 缓存键（图片键）：64 位小写十六进制的 SHA-256，同一清单里不重复。独立图片与文档内嵌的图片是解码后、缩小之前的像素
    /// （宽、高各 4 字节小端，再接 RGB 字节）；PDF 的整页渲染图在前面再接渲染器的标识（渲染器与版本、分辨率），渲染器升级
    /// 或分辨率改变后键随之改变。核心只核对格式，不解释键的构成。
    #[schemars(pattern(r"^[0-9a-f]{64}$"))]
    pub key: String,
    /// 像素数（宽 × 高）：核心据此估算识别耗时，至少 1。
    #[schemars(range(min = 1))]
    pub pixels: u64,
}

/// `ocr-cache`：核心对 `ocr-plan` 的答复（ADR-0038 D86 第 1、2 点）。命中的项 worker 不再识别，直接用这里的行输出块，
/// 并在 `image` 块上带 `ocr_cached = true`；未命中的照常识别。
///
/// 时限按完成的项兑现（D86 第 2 点）：核心每收到一个完整识别的 `image` 块（带 `ocr_key`、不是取自缓存）就把墙钟时限后推
/// `per_item_ms`，至多推未命中的项数次、总时限不超过 4 小时；worker 的时间预算同样按自己完成的项数增长：
/// `min(task.ocr.budget_ms + 已完成项数 × per_item_ms, max_budget_ms)`。worker 应在每张图的块发出后立即冲刷 IR 帧，
/// 核心才能及时续期。
///
/// 携带 OCR 出的明文，不实现 `Debug`（LOG-004）。缓存的行由核心从本文档此前的解析结果里取（同一文档内，D86 第 3 点）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OcrCacheReply {
    /// 每完成一项（完整识别一张图）时间预算增加的毫秒数（暂定 30 秒，验收时按实测的每页耗时校正）。
    #[schemars(range(min = 1))]
    pub per_item_ms: u64,
    /// 时间预算的上限（毫秒）：与 `task.ocr.budget_ms` 同一起点（收到 `task` 时）；按未命中的项数全部兑现后的预算，不超过
    /// 4 小时总时限对应的预算。没有可延长的余地时等于 `task.ocr.budget_ms`。
    #[schemars(range(min = 1))]
    pub max_budget_ms: u64,
    /// 命中的项，按 `item` 升序、不重复。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hits: Vec<OcrCacheHit>,
}

/// `ocr-cache` 的一项命中。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OcrCacheHit {
    /// 对应 `ocr-plan.items` 的下标（从 0 起）。
    pub item: u32,
    /// 识别出的行，按阅读顺序；可以为空（识别过、零行）。至多 [`OCR_CACHE_MAX_LINES`] 行。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 2_000))]
    pub lines: Vec<OcrCacheLine>,
}

/// 缓存里的一行 OCR：文本、置信度与在送进 OCR 的像素上的位置（`px`，取整）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OcrCacheLine {
    /// 识别出的文本。
    pub text: String,
    /// 置信度，0–1。
    #[schemars(range(min = 0.0, max = 1.0))]
    pub confidence: f32,
    /// 左上角横坐标（像素）。
    pub x: u32,
    /// 左上角纵坐标（像素）。
    pub y: u32,
    /// 宽度（像素）。
    pub width: u32,
    /// 高度（像素）。
    pub height: u32,
}

// ---------------------------------------------------------------------------
// done
// ---------------------------------------------------------------------------

/// `done.status`：worker 怎样结束这个任务（规范第 8.5 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DoneStatus {
    /// 成功；要求已收到 `ir-head`。
    Ok,
    /// 这个种类处理不了（任务记 `unsupported`）。容器内细分出“暂不支持”的格式时也用它结束（ADR-0036 D60 第 5 点）：
    /// 这时 `redirect_to` 可带细分后的族，核心把它写进 `unsupported` 结果行的 `detected`。
    Unsupported,
    /// 文件已加密，需要口令（任务记 `blocked`）。与 [`DoneStatus::Ok`] 一样要求已收到 `ir-head`、可以带子文件
    /// （ADR-0036 D63 第 3 点，切片 5 起）：部分加密的容器先展开能展开的，已发出的 IR 与未加密成员照常落库；
    /// 头部也加密的容器（7z 的加密头）发一个只有 `ir-head` 的 IR（没有任何块），照此结束。
    PasswordRequired,
    /// 解析失败（原因 `parse_error`）。
    Failed,
    /// worker 判定了炸弹特征（ADR-0036 D62 第 2 点：单个成员超过 64 MiB 且超过压缩后字节的 1,000 倍、ZIP 条目区间重叠、
    /// 解压总量远大于压缩数据）：核心把这次尝试记为原因 `archive_limit`（不重试），已收到的 IR 与暂存的子文件丢弃。
    /// 不要求 `ir-head`；与 `failed` 的区别只在核心记的原因。
    ArchiveLimit,
    /// 魔数与种类不符，改派给 `redirect_to` 指出的魔数族；只允许在发出任何 `child` 或 IR 帧之前。
    Redirect,
}

/// 魔数族：`done.redirect_to` 的取值与种类声明的分派依据（规范第 7.1、7.5 节）。
///
/// 只追加、不改含义。前 21 个是切片 3、4 的族（按文件头部的魔数认）；切片 5 追加的是**容器内细分**与几种二进制文本格式的族
/// （ADR-0036 D60 第 5、6 点、D66、D70）。每个族由谁认出、之后交给谁，见各项说明；核心的分派表在
/// `clairmap-core` 的 `modules/parse/kinds.rs`（`FAMILY_TABLE`、`EXTENSION_FAMILIES`），worker 的嗅探与细分在
/// `clairmap-worker` 的 `kinds/text/magic.rs` 与 `kinds/container/`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MagicFamily {
    /// ZIP 容器（含 OOXML、ODF、JAR 等）。头部魔数 `PK\x03\x04`；`text` 种类嗅到后改派给 `container` 种类（`clairmap.archive`），
    /// 细分（docx、xlsx、apk……）在容器种类里做。
    Zip,
    /// OLE 复合文档（CFB：旧版 Office、MSG 等）。头部魔数 `D0 CF 11 E0 A1 B1 1A E1`；改派给 `container` 种类，细分在它里做。
    Ole,
    /// PDF。
    Pdf,
    /// RTF。
    Rtf,
    /// gzip。
    Gzip,
    /// bzip2。
    Bzip2,
    /// xz。
    Xz,
    /// 7z。
    SevenZip,
    /// RAR。
    Rar,
    /// tar（`ustar` 标记）。
    Tar,
    /// PNG。
    Png,
    /// JPEG。
    Jpeg,
    /// GIF。
    Gif,
    /// BMP。
    Bmp,
    /// TIFF。
    Tiff,
    /// WebP。
    Webp,
    /// SQLite 数据库。
    Sqlite,
    /// Windows PE 可执行文件。
    Pe,
    /// ELF 可执行文件。
    Elf,
    /// pcap 抓包文件。
    Pcap,
    /// pcapng 抓包文件。
    Pcapng,
    /// 没有可识别的魔数、内容是文本。
    Text,
    // ---- 以下为切片 5 追加（ADR-0036 D60 第 5、6 点）----
    /// ZIP 细分：Word 2007+ 文档（`word/document.xml`）。容器种类认出；本版没有解析器，以 `unsupported` 结束，随切片 7 登记。
    Docx,
    /// ZIP 细分：PowerPoint 2007+ 演示文稿（`ppt/presentation.xml`）。同上，随切片 7。
    Pptx,
    /// ZIP 细分：ODF 文本文档（`mimetype` 为 `application/vnd.oasis.opendocument.text`）。同上，随切片 7。
    Odt,
    /// ZIP 细分：ODF 演示文稿。同上，随切片 7。
    Odp,
    /// OLE 细分：Word 97–2003 文档（`WordDocument` 流；WPS 的 `.wps` 同）。容器种类认出；`unsupported`，随切片 7。
    Doc,
    /// OLE 细分：PowerPoint 97–2003 演示文稿（`PowerPoint Document` 流；`.dps` 同）。`unsupported`，随切片 7。
    Ppt,
    /// OLE 细分：老版 Visio 绘图（`VisioDocument` 流，`.vsd`）。`unsupported`（vsdx 由 `clairmap.visio` 处理，另算 Zip）。
    Vsd,
    /// OLE 里的 `EncryptedPackage` 流：整体加密的 Office 文档（Office 2007+ 的加密文档都包成 OLE）。容器种类的 `clairmap.identify`
    /// 只识别：`ok` 结束，只有 `metadata` 块（版本、加密方案），质量标记 `encrypted`，不解密、不等口令（D66 第 9 点）。
    EncryptedOffice,
    /// ZIP 细分：Android 安装包（`AndroidManifest.xml`）。交给容器种类的 `clairmap.app`（D70；第三波 5c 实现前 `unsupported`）。
    Apk,
    /// ZIP 细分：Android App Bundle（`base/manifest/AndroidManifest.xml`）。交给 `clairmap.app`。
    Aab,
    /// ZIP 细分：拆分安装包（`split_config.*.apk` 或多个 `*.apk` 在根目录）。交给 `clairmap.app`，每个 apk 作为子文件再解析。
    Xapk,
    /// ZIP 细分：iOS 应用包（`Payload/` 下有 `*.app/`）。交给 `clairmap.app`。
    Ipa,
    /// ZIP 细分：鸿蒙应用包（`module.json` 或 `config.json`）。交给 `clairmap.app`。
    Hap,
    /// 微信小程序包（首字节 `0xBE`、头部第 14 字节 `0xED`）。`text` 种类嗅到后改派给 `container` 种类的 `clairmap.app`（D70 第 6 点）。
    Wxapkg,
    /// KeePass 数据库（魔数 `9A A2 D9 03`）。`text` 种类的 `clairmap.identify` 只识别：`metadata`（版本、加密算法），标记 `encrypted`。
    Kdbx,
    /// Windows 事件日志（魔数 `ElfFile\0`）。`text` 种类的 `clairmap.evtx` 解析。
    Evtx,
    /// Java 密钥库（JKS 与 JCEKS 同一个魔数 `FE ED FE ED`）。`text` 种类的 `clairmap.keys` 提取元数据，加密的条目标记 `encrypted`。
    Jks,
    /// PGP 对象（ASCII 装甲 `-----BEGIN PGP MESSAGE-----` 等，或二进制包标签 1、3、5、6、7、8、18 的第一个包）。
    /// `text` 种类的 `clairmap.identify` 只识别：加密消息标 `encrypted`，其余只列包类型。
    Pgp,
    /// Microsoft Access 数据库（魔数 `Standard Jet DB` 或 `Standard ACE DB`）。没有专门解析器：`text` 种类走字符串兜底，
    /// `format.detected` 写 `mdb`（D66 第 9 点）。
    Mdb,
}

/// `done.stats`：worker 自报的计数；必须与核心自己的计数一致，不符是协议违规（规范第 8.5 节）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoneStats {
    /// 发出的块数。
    pub blocks: u32,
    /// 发出的子文件数。
    pub children: u32,
    /// 发出的外部引用数。
    pub external_refs: u32,
    /// 因限额略去的块数。
    pub omitted_blocks: u32,
    /// 因限额略去的子文件数。
    pub omitted_children: u32,
    /// 因限额略去的字节数。
    pub omitted_bytes: u64,
    /// 被截断的文本数。
    pub truncated_texts: u32,
}

/// `done.warnings`：告警分类计数，键固定（规范第 8.5、11.6 节）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoneWarnings {
    /// 截断。
    pub truncated: u32,
    /// 去掉了 NUL 的字符串数。
    pub nul_removed: u32,
    /// 外部引用。
    pub external_refs: u32,
    /// 隐藏内容。
    pub hidden_content: u32,
}

/// `done`：worker 的最后一帧（规范第 8.5 节）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Done {
    /// 结束方式。
    pub status: DoneStatus,
    /// `redirect` 时必带：识别出的魔数族。`unsupported` 时可选：容器内细分后认出的族（如 `docx`），核心写进结果行的 `detected`
    /// （ADR-0036 D60 第 5 点）。其他状态下不带；带了是协议违规。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect_to: Option<MagicFamily>,
    /// 质量标记（ir.md 第 8 节）；`stats` 报告有略去时必须含 `truncated`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 16))]
    pub quality: Vec<QualityFlag>,
    /// 计数。
    #[serde(default)]
    pub stats: DoneStats,
    /// 告警分类计数。
    #[serde(default)]
    pub warnings: DoneWarnings,
    /// 可用的候选口令在 `task.passwords` 里的下标（从 0 起；ADR-0036 D63 第 1 点，切片 5 新增的可选字段）。核心据它给口令本
    /// 里那一条记一次成功（最近一次成功的时间决定列表顺序）。只在 `ok` 与 `password_required` 下出现：`password_required`
    /// 时表示这个口令解开了一部分成员、其余成员等别的口令；`task.passwords` 为空时下标越界，都是协议违规。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_index: Option<u32>,
}

// ---------------------------------------------------------------------------
// 自检进程的卷自检
// ---------------------------------------------------------------------------

/// `probe`：核心下发要检查的根目录清单，只发给 `selfcheck` 种类（规范第 3.8、8.5 节）。
///
/// 路径来自核心，不是不可信数据；经管道交付，不经命令行。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    /// 根目录路径，1–256 项（暂定）；每项至多 32,767 个 UTF-16 单元（Schema 的长度按字符计，核心另按 UTF-16 单元检查）。
    #[schemars(length(min = 1, max = 256), inner(length(min = 1, max = 32767)))]
    pub roots: Vec<String>,
}

/// `probe-result`：与 `probe.roots` 一一对应、等长的枚举列表；不回传路径（规范第 8.5 节）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProbeResult {
    /// 每个根目录的结果。
    #[schemars(length(min = 1, max = 256))]
    pub results: Vec<RootAccess>,
}

/// 在沙箱里以列目录权限打开一个根目录的结果（规范第 3.8 节）。`opened` 即“沙箱挡不住的卷”。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RootAccess {
    /// 打开成功：沙箱挡不住这个卷。
    Opened,
    /// 拒绝访问。
    Denied,
    /// 不存在或设备未就绪。
    Absent,
    /// 其他错误；自检超时或失败时没有答复的根也记它。
    Error,
}

// ---------------------------------------------------------------------------
// 结果、原因与缺失项（尝试记录、审计 detail、结果数据与 doctor 共用）
// ---------------------------------------------------------------------------

/// 一次尝试的结果（`job_attempt.result`，规范第 13 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AttemptResult {
    /// 成功。
    Done,
    /// 失败（原因见 [`Reason`]）。
    Failed,
    /// 没有可用的解析器。
    Unsupported,
    /// 需要外部条件（如加密文件的口令）。
    Blocked,
    /// 被中断（启动恢复、运行中止）。
    Interrupted,
    /// 被改派（不算一次尝试）。
    Redirected,
}

/// 失败原因（规范第 8.9、12.5 节）：尝试记录的 `reason`、`job_task.error_class`、审计 detail 的计数键共用。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// 进程异常退出、被信号终止、以 `panic` 保留码退出（可重试）。
    Crashed,
    /// 核心自身的错误（可重试）。
    Internal,
    /// 对象文件被别的程序占用（Windows；可重试）。
    Locked,
    /// 写暂存区或提交结果时磁盘空间不足（可重试）。
    InsufficientSpace,
    /// 墙钟或 CPU 超限。
    Timeout,
    /// 内存超限（作业通知、以 `alloc_failed` 保留码退出等，规范第 6.4 节）。
    MemoryLimit,
    /// 累计输出超过 `max_output`。
    OutputLimit,
    /// 协议违规。
    ProtocolViolation,
    /// IR 不合 Schema 或内容限额。
    SchemaInvalid,
    /// 子文件超过预算或层数，或 worker 以 `done.status = archive_limit` 报告了炸弹特征（ADR-0036 D62 第 2 点）。
    ArchiveLimit,
    /// Linux 上因 seccomp 被终止（SIGSYS）。
    SandboxViolation,
    /// `done.status = failed`。
    ParseError,
    /// 读对象认证失败、对象缺失。
    Integrity,
    /// 运行级：外部读回不一致、实际等级低于最低等级、自检进程失败、网络自检失败（不算尝试）。
    SandboxUnavailable,
    /// 运行级：产品自己的位置在沙箱挡不住的卷上（不算尝试）。
    LocationUnprotected,
    /// 运行级：`hello` 超时、不合 Schema、版本或种类不符，或以其他自检退出码退出（不算尝试）。
    WorkerUnavailable,
    /// 尝试被中断（启动恢复、运行中止）。
    Interrupted,
    /// YARA 规则源码在 worker 里编译失败（切片 8，ADR-0039 D92 第 4 点；不重试：同一规则集对每份文档都编译不过）。
    /// 只出现在 `classify` 任务上；规则包里的哪条规则出错由 `rule check` 报告。
    YaraCompile,
}

impl Reason {
    /// 可重试的原因：`crashed`、`internal`、`locked`、`insufficient_space`（规范第 12.5 节）。
    pub const fn is_retryable(self) -> bool {
        matches!(
            self,
            Reason::Crashed | Reason::Internal | Reason::Locked | Reason::InsufficientSpace
        )
    }

    /// 运行级的原因：不算尝试，任务回 `queued`，本次运行结束（规范第 12.5 节）。
    pub const fn is_run_level(self) -> bool {
        matches!(
            self,
            Reason::SandboxUnavailable | Reason::LocationUnprotected | Reason::WorkerUnavailable
        )
    }
}

/// 缺失项代号（规范第 5.2 节的 `missing`）：必备能力、F 的档位、第 3.7 节的加固项（含只记录的项）。
///
/// 声明顺序就是 `missing` 列表的排列顺序（必备能力 → F → Windows 加固项 → Linux 只记录的项）。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    /// 必备：写。
    W,
    /// 必备：网络。
    N,
    /// 必备：进程。
    P,
    /// 必备：回收。
    K,
    /// 必备：转储。
    D,
    /// 必备：启动卫生。
    H,
    /// 必备：无共享可写状态。
    S,
    /// 必备：资源。
    R,
    /// F 只到“宽”。
    FReadWide,
    /// F 只到“仅锁死”（Linux L1）。
    FLockOnly,
    /// F 无。
    FNone,
    /// Windows 加固项：禁用 win32k 系统调用。
    Win32k,
    /// Windows 加固项：禁止动态代码。
    DynamicCode,
    /// Windows 加固项：严格句柄检查。
    StrictHandle,
    /// Windows 加固项：禁扩展点。
    ExtensionPoint,
    /// Windows 加固项：禁非系统字体。
    Font,
    /// Windows 加固项：禁远程映像。
    ImageRemote,
    /// Windows 加固项：禁低完整性映像。
    ImageLowIl,
    /// Windows 加固项：强制 ASLR（含自底向上、高熵）。
    Aslr,
    /// Windows 加固项：堆损坏即终止。
    HeapTerminate,
    /// Windows 加固项：CFG。
    Cfg,
    /// Windows 加固项：CET 影子栈（系统或 CPU 不支持时不算缺失）。
    Cet,
    /// Windows 加固项：进程与主线程对象只给 SYSTEM 的权限。
    ProcDacl,
    /// Windows 加固项：作业“未处理异常即终止”。
    JobDie,
    /// Windows 加固项：继承核心的错误模式。
    ErrorMode,
    /// Linux 只记录：cgroup 内存限额。
    Cgroup,
    /// Linux 只记录：pidfd。
    Pidfd,
    /// Linux 只记录：Landlock 网络规则（ABI 4 起；不计入 N）。
    LandlockNet,
    /// Linux 只记录：Landlock 作用域限制（ABI 6 起）。
    LandlockScope,
}

impl Missing {
    /// 是否是必备能力（任一缺失即 L0）。
    pub const fn is_required(self) -> bool {
        matches!(
            self,
            Missing::W
                | Missing::N
                | Missing::P
                | Missing::K
                | Missing::D
                | Missing::H
                | Missing::S
                | Missing::R
        )
    }

    /// 是否是只记录、不影响等级的项（`cgroup`、`pidfd`、`landlock_net`、`landlock_scope`）。
    pub const fn is_record_only(self) -> bool {
        matches!(
            self,
            Missing::Cgroup | Missing::Pidfd | Missing::LandlockNet | Missing::LandlockScope
        )
    }
}

// ---------------------------------------------------------------------------
// 保留退出码
// ---------------------------------------------------------------------------

/// worker 的保留退出码（W1；规范第 6.4、8.9 节）。Windows 与 Linux 共用。
///
/// 取值都在 80–99：避开 0、1、2、3（Windows C 运行库 `abort`）、64–78（sysexits）、101（Rust panic）、
/// 126–255（shell 约定与 Linux 的 128+信号），也远离 Windows 的 NTSTATUS 高位值（`0xC0000000` 起）。
/// Linux 上退出码只取低 8 位，所以都小于 128。
///
/// 分三组：
/// - `hello` 之前的自检失败：每一步一个码，从 [`SELF_CHECK_FIRST`] 起按启动序列（规范第 7.2、4.6 节）连续编号，
///   最后一步是网络自检 [`NET_CHECK_FAILED`]。核心对 `NET_CHECK_FAILED` 记 `n` 缺失、`sandbox_unavailable`，
///   对其余自检码记 `worker_unavailable`；
/// - [`PANIC`] 记 `crashed`，[`ALLOC_FAILED`] 记 `memory_limit`；
/// - 其余一律按异常退出处理。
///
/// 某一步在某个平台上没有（如 Windows 上 Landlock 与 seccomp 是空操作），那个码在该平台上就不会出现。
pub mod exit_code {
    /// 第一个自检码。
    pub const SELF_CHECK_FIRST: i32 = 80;
    /// `main` 第一行：设不可转储与其余进程加固失败。
    pub const HARDEN_FAILED: i32 = 80;
    /// 固定参数（种类标识、协议版本）不合格或与本构建不符。
    pub const ARGS_INVALID: i32 = 81;
    /// 预加载代码、库与模型失败。
    pub const PRELOAD_FAILED: i32 = 82;
    /// 锁死前的线程数不为 1，或读不到线程数（Linux `/proc/self/status`）。
    pub const THREAD_COUNT_FAILED: i32 = 83;
    /// 锁死前列出全部 fd 或句柄失败。
    pub const FD_SNAPSHOT_FAILED: i32 = 84;
    /// 施加 Landlock 失败（硬性要求模式）。
    pub const LANDLOCK_FAILED: i32 = 85;
    /// 安装 seccomp 过滤器失败（含内核不支持线程同步且线程数大于 1）。
    pub const SECCOMP_FAILED: i32 = 86;
    /// fd 或句柄复查不过：除 0、1、2 外出现了只读普通文件以外的 fd。
    pub const FD_CHECK_FAILED: i32 = 87;
    /// 打开白名单外的固定路径竟然成功。
    pub const PATH_READ_CHECK_FAILED: i32 = 88;
    /// 以写方式打开白名单内的固定路径竟然成功。
    pub const PATH_WRITE_CHECK_FAILED: i32 = 89;
    /// 网络自检失败（`hello` 前的最后一步）。
    pub const NET_CHECK_FAILED: i32 = 90;
    /// 最后一个自检码。
    pub const SELF_CHECK_LAST: i32 = NET_CHECK_FAILED;

    /// panic：panic 钩子里直接以它结束整个进程（不展开、不 abort），核心记 `crashed`。
    pub const PANIC: i32 = 98;
    /// 不可失败的分配失败：全局分配器以它结束整个进程，核心记 `memory_limit`。
    pub const ALLOC_FAILED: i32 = 99;

    /// 全部保留退出码，按数值排序。
    pub const ALL: [i32; 13] = [
        HARDEN_FAILED,
        ARGS_INVALID,
        PRELOAD_FAILED,
        THREAD_COUNT_FAILED,
        FD_SNAPSHOT_FAILED,
        LANDLOCK_FAILED,
        SECCOMP_FAILED,
        FD_CHECK_FAILED,
        PATH_READ_CHECK_FAILED,
        PATH_WRITE_CHECK_FAILED,
        NET_CHECK_FAILED,
        PANIC,
        ALLOC_FAILED,
    ];

    /// 是否是 `hello` 之前的自检码（含 [`NET_CHECK_FAILED`]）。
    pub const fn is_self_check(code: i32) -> bool {
        code >= SELF_CHECK_FIRST && code <= SELF_CHECK_LAST
    }
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<Hello>("worker.hello", WORKER_PROTOCOL_VERSION),
        contract::<Task>("worker.task", WORKER_PROTOCOL_VERSION),
        contract::<ReadRequest>("worker.read", WORKER_PROTOCOL_VERSION),
        contract::<ChildHeader>("worker.child", WORKER_PROTOCOL_VERSION),
        contract::<IrHead>("worker.ir-head", WORKER_PROTOCOL_VERSION),
        contract::<IrBlocks>("worker.ir-blocks", WORKER_PROTOCOL_VERSION),
        contract::<IrRefs>("worker.ir-refs", WORKER_PROTOCOL_VERSION),
        contract::<Done>("worker.done", WORKER_PROTOCOL_VERSION),
        contract::<Probe>("worker.probe", WORKER_PROTOCOL_VERSION),
        contract::<ProbeResult>("worker.probe-result", WORKER_PROTOCOL_VERSION),
        contract::<OcrPlan>("worker.ocr-plan", WORKER_PROTOCOL_VERSION),
        contract::<OcrCacheReply>("worker.ocr-cache", WORKER_PROTOCOL_VERSION),
        contract::<Classified>("worker.classified", WORKER_PROTOCOL_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use serde::Serialize;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    use super::*;
    use crate::ir::ChildRelation;

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn limits() -> TaskLimits {
        TaskLimits {
            max_blocks: 5_000_000,
            max_block_text: 1 << 20,
            max_depth: 64,
            max_string: 4096,
            max_child_refs: 1000,
            max_external_refs: 100_000,
            max_output: 256 << 20,
            output_stop: (256 << 20) / 10 * 9,
            max_frame: MAX_FRAME_BYTES,
            max_read: MAX_READ_BYTES,
            read_quota: 64 << 20,
            max_children: 0,
            max_child_bytes: 0,
        }
    }

    fn hello() -> Hello {
        Hello {
            protocol: WORKER_PROTOCOL_VERSION,
            worker_kind: WorkerKind::Selfcheck,
            worker_version: "0.1.0".into(),
            locked: true,
            self_applied: vec![SelfApplied::Landlock, SelfApplied::Seccomp],
            landlock_abi: 6,
            net_check: NetCheck::SocketDenied,
        }
    }

    fn task() -> Task {
        Task {
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: TaskKind::Parse,
            input_len: 42,
            input_sha256: SHA.into(),
            format_hint: Some("docx".into()),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            ocr: None,
            yara: None,
        }
    }

    fn ir_head() -> IrHead {
        IrHead {
            ir_version: crate::ir::IR_VERSION,
            sha256: SHA.into(),
            size: 42,
            format: IrHeadFormat {
                detected: "docx".into(),
                extension_mismatch: false,
                encoding: None,
                markdown_tables: None,
            },
            parser: ParserInfo {
                id: "clairmap.test".into(),
                version: "0.1.0".into(),
            },
        }
    }

    fn ir_blocks() -> IrBlocks {
        IrBlocks {
            first: 0,
            blocks: vec![
                WireBlock {
                    kind: BlockKind::Heading { level: 1 },
                    text: "标题".into(),
                    locator: Locator::default(),
                    parent: None,
                    hidden: None,
                    origin: TextOrigin::Native,
                    confidence: None,
                },
                WireBlock {
                    kind: BlockKind::Paragraph,
                    text: "正文".into(),
                    locator: Locator {
                        page: Some(1),
                        ..Locator::default()
                    },
                    parent: Some(0),
                    hidden: Some(HiddenReason::Text),
                    origin: TextOrigin::Ocr,
                    confidence: Some(0.5),
                },
            ],
        }
    }

    fn ir_refs() -> IrRefs {
        IrRefs {
            children: vec![ChildRef {
                name: "a.txt".into(),
                sha256: SHA.into(),
                size: 3,
                relation: ChildRelation::ArchiveMember,
                name_raw: None,
                name_encoding: None,
                modified: None,
            }],
            external_refs: vec![WireExternalRef {
                kind: ExternalRefKind::RemoteTemplate,
                target: "http://example.invalid/t.dotm".into(),
                block: Some(1),
            }],
        }
    }

    fn done() -> Done {
        Done {
            status: DoneStatus::Ok,
            redirect_to: None,
            quality: vec![QualityFlag::Truncated],
            stats: DoneStats {
                blocks: 2,
                omitted_blocks: 1,
                ..DoneStats::default()
            },
            warnings: DoneWarnings {
                truncated: 1,
                ..DoneWarnings::default()
            },
            password_index: None,
        }
    }

    fn probe() -> Probe {
        Probe {
            roots: vec!["C:\\".into(), "\\\\?\\Volume{0}\\".into()],
        }
    }

    fn probe_result() -> ProbeResult {
        ProbeResult {
            results: vec![RootAccess::Denied, RootAccess::Opened],
        }
    }

    /// 往返一致，且在顶层加一个未知字段后被拒绝。
    fn roundtrip_and_reject_unknown<T: Serialize + DeserializeOwned + PartialEq>(sample: &T) {
        let value = serde_json::to_value(sample).expect("序列化");
        let back: T = serde_json::from_value(value.clone()).expect("反序列化");
        assert!(back == *sample, "往返不一致：{value}");
        let mut extra = value;
        extra["unexpected"] = json!(true);
        assert!(
            serde_json::from_value::<T>(extra).is_err(),
            "未知字段必须被拒绝"
        );
    }

    fn rejects<T: DeserializeOwned>(value: Value) -> bool {
        serde_json::from_value::<T>(value).is_err()
    }

    #[test]
    fn sbx_006_frame_header_roundtrips_for_every_kind() {
        for kind in FrameKind::ALL {
            for len in [1, 2, 255, 65_536, MAX_READ_BYTES, MAX_FRAME_BYTES] {
                let header = FrameHeader { kind, len };
                let raw = header.encode();
                assert_eq!(raw[4], kind.as_u8());
                assert_eq!(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]), len);
                assert_eq!(FrameHeader::decode(raw, MAX_FRAME_BYTES), Ok(header));
            }
        }
        // 类型字节一经发布不改（规范第 8.3 节）。
        let bytes: Vec<u8> = FrameKind::ALL.iter().map(|kind| kind.as_u8()).collect();
        assert_eq!(bytes, (0x01..=0x0E).collect::<Vec<u8>>());
        // 小端：长度 0x0002_0304 的帧头前四字节是 04 03 02 00。
        let raw = FrameHeader {
            kind: FrameKind::Done,
            len: 0x0002_0304,
        }
        .encode();
        assert_eq!(raw, [0x04, 0x03, 0x02, 0x00, 0x09]);
    }

    #[test]
    fn sbx_006_frame_header_rejects_zero_length_oversize_and_unknown_kind() {
        assert_eq!(
            FrameHeader::decode([0, 0, 0, 0, 0x01], MAX_FRAME_BYTES),
            Err(FrameError::ZeroLength)
        );
        // 超过 8 MiB：哪怕调用方给了更大的上限，也按 8 MiB 截住。
        let over = (MAX_FRAME_BYTES + 1).to_le_bytes();
        let raw = [over[0], over[1], over[2], over[3], 0x07];
        assert_eq!(
            FrameHeader::decode(raw, MAX_FRAME_BYTES),
            Err(FrameError::TooLong)
        );
        assert_eq!(FrameHeader::decode(raw, u32::MAX), Err(FrameError::TooLong));
        // 4 GiB 长度头：不分配，直接报错。
        assert_eq!(
            FrameHeader::decode([0xFF, 0xFF, 0xFF, 0xFF, 0x04], MAX_FRAME_BYTES),
            Err(FrameError::TooLong)
        );
        // 调用方给的上限更小时按它。
        assert_eq!(
            FrameHeader::decode([0x01, 0x01, 0, 0, 0x03], 256),
            Err(FrameError::TooLong)
        );
        assert!(FrameHeader::decode([0x00, 0x01, 0, 0, 0x03], 256).is_ok());
        for kind in [0x00, 0x0F, 0x7F, 0x80, 0xFF] {
            assert_eq!(
                FrameHeader::decode([1, 0, 0, 0, kind], MAX_FRAME_BYTES),
                Err(FrameError::UnknownKind(kind))
            );
        }
        // 错误信息不含来自 worker 的字节。
        assert!(!FrameError::UnknownKind(0xAB).to_string().contains("AB"));
        assert!(!FrameError::UnknownKind(171).to_string().contains("171"));
    }

    #[test]
    fn sbx_006_frame_header_decode_never_panics() {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        for kind in 0..=u8::MAX {
            for len in [0_u32, 1, MAX_FRAME_BYTES, MAX_FRAME_BYTES + 1, u32::MAX] {
                let [a, b, c, d] = len.to_le_bytes();
                for max in [0, 1, MAX_FRAME_BYTES, u32::MAX] {
                    let _ = FrameHeader::decode([a, b, c, d, kind], max);
                }
            }
        }
        for _ in 0..100_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let bytes = state.to_le_bytes();
            let raw = [bytes[0], bytes[1], bytes[2], bytes[3], bytes[4]];
            if let Ok(header) = FrameHeader::decode(raw, (state >> 40) as u32) {
                assert!(header.len >= 1 && header.len <= MAX_FRAME_BYTES);
                assert_eq!(header.encode(), raw);
            }
        }
    }

    #[test]
    fn sbx_006_frame_kinds_have_directions_and_registered_contracts() {
        let names: Vec<&str> = crate::registry()
            .iter()
            .map(|contract| contract.name)
            .collect();
        for kind in FrameKind::ALL {
            assert_eq!(FrameKind::from_u8(kind.as_u8()), Some(kind));
            match kind.contract() {
                Some(name) => assert!(names.contains(&name), "{name} 未登记"),
                None => assert_eq!(kind, FrameKind::Data),
            }
        }
        assert_eq!(FrameKind::Task.direction(), FrameDirection::CoreToWorker);
        assert_eq!(FrameKind::Probe.direction(), FrameDirection::CoreToWorker);
        assert_eq!(FrameKind::Data.direction(), FrameDirection::Both);
        assert_eq!(
            FrameKind::ProbeResult.direction(),
            FrameDirection::WorkerToCore
        );
        for name in [
            "worker.hello",
            "worker.task",
            "worker.read",
            "worker.child",
            "worker.ir-head",
            "worker.ir-blocks",
            "worker.ir-refs",
            "worker.done",
            "worker.probe",
            "worker.probe-result",
            "worker.ocr-plan",
            "worker.ocr-cache",
            "worker.classified",
        ] {
            let contract = crate::find_contract(name).expect("已登记");
            assert_eq!(contract.version, WORKER_PROTOCOL_VERSION);
        }
    }

    #[test]
    fn sbx_006_every_control_frame_rejects_unknown_fields() {
        roundtrip_and_reject_unknown(&hello());
        roundtrip_and_reject_unknown(&task());
        roundtrip_and_reject_unknown(&limits());
        roundtrip_and_reject_unknown(&ReadRequest {
            offset: 0,
            len: MAX_READ_BYTES,
        });
        roundtrip_and_reject_unknown(&ChildHeader {
            index: 0,
            size: 3,
            sha256: Some(SHA.into()),
        });
        // 切片 5 起 child 帧可以不带哈希（流式格式的大成员）。
        roundtrip_and_reject_unknown(&ChildHeader {
            index: 1,
            size: 1 << 30,
            sha256: None,
        });
        // 带候选口令的 task 同样严格。
        roundtrip_and_reject_unknown(&Task {
            passwords: Some(vec!["口令".into()]),
            ..task()
        });
        // 带 OCR 设置的 task（切片 6）同样严格；OCR 设置里也拒绝未知字段。
        roundtrip_and_reject_unknown(&Task {
            ocr: Some(OcrSettings {
                enabled: true,
                threads: 4,
                budget_ms: 270_000,
            }),
            ..task()
        });
        assert!(
            serde_json::from_value::<OcrSettings>(json!({
                "enabled": true, "threads": 1, "budget_ms": 1, "gpu": true
            }))
            .is_err()
        );
        roundtrip_and_reject_unknown(&ir_head());
        roundtrip_and_reject_unknown(&ir_blocks());
        roundtrip_and_reject_unknown(&ir_refs());
        roundtrip_and_reject_unknown(&done());
        roundtrip_and_reject_unknown(&probe());
        roundtrip_and_reject_unknown(&probe_result());
        roundtrip_and_reject_unknown(&ocr_plan());
        roundtrip_and_reject_unknown(&ocr_cache());
    }

    fn ocr_plan() -> OcrPlan {
        OcrPlan {
            items: vec![OcrPlanItem {
                key: SHA.into(),
                pixels: 1_700 * 2_200,
            }],
        }
    }

    fn ocr_cache() -> OcrCacheReply {
        OcrCacheReply {
            per_item_ms: 30_000,
            max_budget_ms: 3_570_000,
            hits: vec![OcrCacheHit {
                item: 0,
                lines: vec![OcrCacheLine {
                    text: "TEST SAMPLE".into(),
                    confidence: 0.98,
                    x: 10,
                    y: 20,
                    width: 300,
                    height: 24,
                }],
            }],
        }
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_ocr_plan_and_cache_frames_are_strict() {
        assert_eq!(FrameKind::OcrPlan.as_u8(), 0x0C);
        assert_eq!(FrameKind::OcrCache.as_u8(), 0x0D);
        assert_eq!(FrameKind::OcrPlan.direction(), FrameDirection::WorkerToCore);
        assert_eq!(
            FrameKind::OcrCache.direction(),
            FrameDirection::CoreToWorker
        );
        let mut value = serde_json::to_value(ocr_plan()).expect("序列化");
        value["items"][0]["width"] = json!(1);
        assert!(rejects::<OcrPlan>(value), "计划项拒绝未知字段");
        let mut value = serde_json::to_value(ocr_cache()).expect("序列化");
        value["hits"][0]["lines"][0]["bbox"] = json!([0, 0, 1, 1]);
        assert!(rejects::<OcrCacheReply>(value), "缓存行拒绝未知字段");
        let schema = crate::find_contract("worker.ocr-plan")
            .expect("已登记")
            .schema();
        assert_eq!(
            schema["properties"]["items"]["maxItems"],
            OCR_PLAN_MAX_ITEMS
        );
        // 没有命中时 hits 省略。
        let empty = OcrCacheReply {
            per_item_ms: 30_000,
            max_budget_ms: 1,
            hits: Vec::new(),
        };
        assert_eq!(
            serde_json::to_value(&empty).expect("序列化"),
            json!({ "per_item_ms": 30_000, "max_budget_ms": 1 })
        );
    }

    #[test]
    fn sbx_006_nested_structures_in_frames_reject_unknown_fields() {
        let mut value = serde_json::to_value(task()).expect("序列化");
        value["limits"]["max_cpu"] = json!(1);
        assert!(rejects::<Task>(value), "task.limits");

        let mut value = serde_json::to_value(ir_head()).expect("序列化");
        value["format"]["declared_extension"] = json!("docx");
        assert!(rejects::<IrHead>(value), "ir-head 不带 declared_extension");
        // ING-010：`encoding` 是新增的可选字段，二进制不写；M1 只认四种编码。
        let mut value = serde_json::to_value(ir_head()).expect("序列化");
        assert!(value["format"].get("encoding").is_none());
        value["format"]["encoding"] = json!("gb18030");
        let head: IrHead = serde_json::from_value(value.clone()).expect("gb18030 可读");
        assert_eq!(head.format.encoding, Some(TextEncoding::Gb18030));
        value["format"]["encoding"] = json!("utf-32");
        assert!(rejects::<IrHead>(value), "M1 只认四种编码");
        let mut value = serde_json::to_value(ir_head()).expect("序列化");
        value["parser"]["build"] = json!("x");
        assert!(rejects::<IrHead>(value), "ir-head.parser");

        let mut value = serde_json::to_value(ir_blocks()).expect("序列化");
        value["blocks"][0]["id"] = json!("blk_00000000000000000000000000000000");
        assert!(rejects::<IrBlocks>(value), "块不带 ID");
        let mut value = serde_json::to_value(ir_blocks()).expect("序列化");
        value["blocks"][0]["kind"]["colour"] = json!("red");
        assert!(rejects::<IrBlocks>(value), "块类型里的未知字段");
        let mut value = serde_json::to_value(ir_blocks()).expect("序列化");
        value["blocks"][1]["locator"]["source_span"] = json!({ "start": 0, "end": 1, "x": 2 });
        assert!(rejects::<IrBlocks>(value), "定位里的区间");
        let mut value = serde_json::to_value(ir_blocks()).expect("序列化");
        value["blocks"][1]["parent"] = json!("blk_0");
        assert!(rejects::<IrBlocks>(value), "parent 是到达序号，不是块 ID");

        let mut value = serde_json::to_value(ir_refs()).expect("序列化");
        value["external_refs"][0]["block_id"] = json!("blk_0");
        assert!(rejects::<IrRefs>(value), "外部引用用 block，不用 block_id");
        let mut value = serde_json::to_value(ir_refs()).expect("序列化");
        value["children"][0]["path"] = json!("/etc/passwd");
        assert!(rejects::<IrRefs>(value), "子文件引用");

        let mut value = serde_json::to_value(done()).expect("序列化");
        value["stats"]["bytes_read"] = json!(1);
        assert!(rejects::<Done>(value), "done.stats");
        let mut value = serde_json::to_value(done()).expect("序列化");
        value["warnings"]["other"] = json!(1);
        assert!(rejects::<Done>(value), "done.warnings");
    }

    #[test]
    fn sbx_006_frames_reject_wrong_types_and_values() {
        let mut value = serde_json::to_value(hello()).expect("序列化");
        value["landlock_abi"] = json!(256);
        assert!(rejects::<Hello>(value), "landlock_abi 是 0–255");
        let mut value = serde_json::to_value(hello()).expect("序列化");
        value["net_check"] = json!("passed");
        assert!(rejects::<Hello>(value), "net_check 没有“通过以外”的取值");
        let mut value = serde_json::to_value(hello()).expect("序列化");
        value["worker_kind"] = json!("parse_everything");
        assert!(rejects::<Hello>(value), "未知种类");
        let mut value = serde_json::to_value(done()).expect("序列化");
        value["status"] = json!("partial");
        assert!(rejects::<Done>(value));
        assert!(
            rejects::<ProbeResult>(json!({ "results": ["C:\\"] })),
            "只回枚举"
        );
        assert!(rejects::<ReadRequest>(json!({ "offset": -1, "len": 1 })));
        // 可选字段缺省：done 只给 status 也能读。
        let minimal: Done =
            serde_json::from_value(json!({ "status": "failed" })).expect("最小 done");
        assert_eq!(minimal.stats, DoneStats::default());
        assert!(minimal.quality.is_empty() && minimal.redirect_to.is_none());
    }

    #[test]
    fn sbx_006_enum_literals_are_stable() {
        fn lit<T: Serialize>(value: T) -> String {
            serde_json::to_value(value)
                .expect("序列化")
                .as_str()
                .expect("字符串")
                .to_string()
        }
        assert_eq!(lit(NetCheck::AfdEndpointDenied), "afd_endpoint_denied");
        assert_eq!(lit(NetCheck::AfdConnectDenied), "afd_connect_denied");
        assert_eq!(lit(NetCheck::SocketDenied), "socket_denied");
        assert_eq!(lit(NetBasis::Driver), "driver");
        assert_eq!(lit(NetBasis::Filter), "filter");
        assert_eq!(lit(NetBasis::Seccomp), "seccomp");
        assert_eq!(NetCheck::AfdEndpointDenied.net_basis(), NetBasis::Driver);
        assert_eq!(NetCheck::AfdConnectDenied.net_basis(), NetBasis::Filter);
        assert_eq!(NetCheck::SocketDenied.net_basis(), NetBasis::Seccomp);

        let self_applied: Vec<String> = [
            SelfApplied::Landlock,
            SelfApplied::LandlockNet,
            SelfApplied::LandlockScope,
            SelfApplied::Seccomp,
            SelfApplied::NoDump,
            SelfApplied::Seatbelt,
        ]
        .into_iter()
        .map(lit)
        .collect();
        assert_eq!(
            self_applied,
            [
                "landlock",
                "landlock_net",
                "landlock_scope",
                "seccomp",
                "no_dump",
                "seatbelt"
            ]
        );

        assert_eq!(lit(WorkerKind::Selfcheck), "selfcheck");
        assert_eq!(lit(WorkerKind::Text), "text");
        assert_eq!(lit(WorkerKind::Container), "container");
        assert_eq!(
            serde_json::from_value::<WorkerKind>(json!("text")).expect("反序列化"),
            WorkerKind::Text
        );
        assert_eq!(
            serde_json::from_value::<WorkerKind>(json!("container")).expect("反序列化"),
            WorkerKind::Container
        );
        assert!(
            serde_json::from_value::<WorkerKind>(json!("archives")).is_err(),
            "没有这个种类"
        );
        assert_eq!(WorkerKind::Text.as_str(), "text");
        assert_eq!(WorkerKind::Container.as_str(), "container");
        assert_eq!(lit(TaskKind::Parse), "parse");
        assert_eq!(lit(TaskKind::Classify), "classify");
        assert_eq!(lit(WorkerKind::Yara), "yara");
        assert_eq!(WorkerKind::Yara.as_str(), "yara");
        assert_eq!(
            serde_json::from_value::<WorkerKind>(json!("yara")).expect("反序列化"),
            WorkerKind::Yara
        );
        assert_eq!(
            serde_json::from_value::<TaskKind>(json!("classify")).expect("反序列化"),
            TaskKind::Classify
        );
        assert!(serde_json::from_value::<TaskKind>(json!("extract")).is_err());
        let statuses: Vec<String> = [
            DoneStatus::Ok,
            DoneStatus::Unsupported,
            DoneStatus::PasswordRequired,
            DoneStatus::Failed,
            DoneStatus::ArchiveLimit,
            DoneStatus::Redirect,
        ]
        .into_iter()
        .map(lit)
        .collect();
        assert_eq!(
            statuses,
            [
                "ok",
                "unsupported",
                "password_required",
                "failed",
                "archive_limit",
                "redirect"
            ]
        );
        let access: Vec<String> = [
            RootAccess::Opened,
            RootAccess::Denied,
            RootAccess::Absent,
            RootAccess::Error,
        ]
        .into_iter()
        .map(lit)
        .collect();
        assert_eq!(access, ["opened", "denied", "absent", "error"]);
        assert_eq!(lit(MagicFamily::SevenZip), "seven_zip");
        assert_eq!(lit(MagicFamily::Ole), "ole");
        // 切片 5 追加的族（ADR-0036 D60 第 5、6 点）：序列化名一经发布不改。
        for (family, name) in [
            (MagicFamily::Docx, "docx"),
            (MagicFamily::Pptx, "pptx"),
            (MagicFamily::Odt, "odt"),
            (MagicFamily::Odp, "odp"),
            (MagicFamily::Doc, "doc"),
            (MagicFamily::Ppt, "ppt"),
            (MagicFamily::Vsd, "vsd"),
            (MagicFamily::EncryptedOffice, "encrypted_office"),
            (MagicFamily::Apk, "apk"),
            (MagicFamily::Aab, "aab"),
            (MagicFamily::Xapk, "xapk"),
            (MagicFamily::Ipa, "ipa"),
            (MagicFamily::Hap, "hap"),
            (MagicFamily::Wxapkg, "wxapkg"),
            (MagicFamily::Kdbx, "kdbx"),
            (MagicFamily::Evtx, "evtx"),
            (MagicFamily::Jks, "jks"),
            (MagicFamily::Pgp, "pgp"),
            (MagicFamily::Mdb, "mdb"),
        ] {
            assert_eq!(lit(family), name);
            assert_eq!(
                serde_json::from_value::<MagicFamily>(json!(name)).expect("反序列化"),
                family
            );
        }
    }

    // REQ: SEC-006（口令不进输出）；REQ: LOG-004
    #[test]
    fn sec_006_task_debug_never_shows_candidate_passwords() {
        let secret = "Tr0ub4dor&3-口令-🔑";
        let mut with_passwords = task();
        with_passwords.passwords = Some(vec![secret.into(), "another".into(), String::new()]);
        let debug = format!("{with_passwords:?}");
        assert!(debug.contains("Task"), "{debug}");
        assert!(debug.contains("passwords: Some(3)"), "{debug}");
        assert!(!debug.contains(secret), "Debug 输出了口令");
        assert!(!debug.contains("another"), "Debug 输出了口令");
        assert!(!debug.contains("passwords: Some(["), "{debug}");
        // 引用、选项、元组里的 Task 也走手写的 Debug。（`Vec<String>` 自己的 Debug 当然照常输出内容，
        // 所以核心一侧口令放在 `Zeroizing` 里，不直接拿 `Task` 的字段去打印。）
        let nested = format!(
            "{:?} {:?} {:?}",
            with_passwords,
            Some(&with_passwords),
            (&with_passwords,)
        );
        assert!(
            !nested.contains(secret) && !nested.contains("another"),
            "{nested}"
        );
        assert!(
            format!("{:?}", with_passwords.passwords.as_ref().map(Vec::len)).contains("Some(3)")
        );
        let none = task();
        assert!(
            format!("{none:?}").contains("passwords: None"),
            "没有口令时如实报 None"
        );
        // 走管道的形态照常带着口令（worker 要用），但那是序列化，不是 Debug。
        let wire = serde_json::to_value(&with_passwords).expect("序列化");
        assert_eq!(wire["passwords"][0], json!(secret));
    }

    // REQ: EXT-003（YARA 任务的形状与限额，ADR-0039 D92 第 2 点）
    #[test]
    fn ext_003_yara_task_limits() {
        let digest = "ab".repeat(32);
        let make = |sources: Vec<YaraSource>, digest: &str| YaraTask {
            ruleset_digest: digest.to_string(),
            sources,
            compile_only: false,
        };
        let source = |index: u32, len: usize| YaraSource {
            index,
            source: "a".repeat(len),
        };
        // 空清单合法（没有启用的 YARA 规则）。
        assert!(yara_task_is_valid(&make(Vec::new(), &digest)));
        // 个数、单条与合计大小、下标连续。
        assert!(yara_task_is_valid(&make(
            vec![source(0, 1), source(1, YARA_SOURCE_MAX_BYTES)],
            &digest
        )));
        assert!(!yara_task_is_valid(&make(
            vec![source(0, YARA_SOURCE_MAX_BYTES + 1)],
            &digest
        )));
        assert!(!yara_task_is_valid(&make(
            (0..=YARA_SOURCES_MAX as u32)
                .map(|index| source(index, 0))
                .collect(),
            &digest
        )));
        assert!(
            yara_task_is_valid(&make(
                (0..YARA_SOURCES_MAX as u32)
                    .map(|index| source(index, 0))
                    .collect(),
                &digest
            )),
            "恰好 {YARA_SOURCES_MAX} 条"
        );
        // 合计 4 MiB：64 条 × 64 KiB 合法，65 条不合法。
        let full = YARA_TOTAL_MAX_BYTES / YARA_SOURCE_MAX_BYTES;
        assert_eq!(full, 64);
        let many = |count: usize| {
            (0..count as u32)
                .map(|index| source(index, YARA_SOURCE_MAX_BYTES))
                .collect::<Vec<_>>()
        };
        assert!(yara_task_is_valid(&make(many(full), &digest)));
        assert!(!yara_task_is_valid(&make(many(full + 1), &digest)));
        // 序列化后的长度：4 MiB 的普通字符放得进一帧；同样 4 MiB 的控制字符（`\u0001`，转义后 6 倍）放不进，
        // 尽管按原始字节数是合规的。
        assert!(yara_task_fits_frame(&make(many(full), &digest)));
        let control = |count: usize| {
            (0..count as u32)
                .map(|index| YaraSource {
                    index,
                    source: "\u{1}".repeat(YARA_SOURCE_MAX_BYTES),
                })
                .collect::<Vec<_>>()
        };
        let escaped = make(control(full), &digest);
        assert!(yara_task_is_valid(&escaped));
        assert!(!yara_task_fits_frame(&escaped));
        // 边界：序列化后恰好留出余量的放得进，多一个字节放不进。
        let fixed = serde_json::to_vec(&make(vec![source(0, 0)], &digest))
            .expect("JSON")
            .len();
        let room = MAX_FRAME_BYTES as usize - YARA_TASK_FRAME_RESERVE - fixed;
        let exact = |len: usize| {
            make(
                vec![YaraSource {
                    index: 0,
                    source: "a".repeat(len),
                }],
                &digest,
            )
        };
        assert!(yara_task_fits_frame(&exact(room)));
        assert!(!yara_task_fits_frame(&exact(room + 1)));
        // 下标必须唯一且从 0 起连续。
        for sources in [
            vec![source(1, 1)],
            vec![source(0, 1), source(0, 1)],
            vec![source(0, 1), source(2, 1)],
            vec![source(1, 1), source(0, 1)],
        ] {
            assert!(!yara_task_is_valid(&make(sources, &digest)), "下标不连续");
        }
        // 摘要必须是 64 位小写十六进制。
        for bad in [
            String::new(),
            "ab".repeat(31),
            "ab".repeat(33),
            "AB".repeat(32),
            "g".repeat(64),
        ] {
            assert!(!yara_task_is_valid(&make(Vec::new(), &bad)), "{bad}");
        }

        // 往返一致、拒绝未知字段；`compile_only` 缺省为假。
        let sample = YaraTask {
            ruleset_digest: digest.clone(),
            sources: vec![YaraSource {
                index: 0,
                source: "rule t { condition: true }".into(),
            }],
            compile_only: true,
        };
        roundtrip_and_reject_unknown(&sample);
        roundtrip_and_reject_unknown(&YaraSource {
            index: 3,
            source: "rule u { condition: false }".into(),
        });
        let minimal: YaraTask = serde_json::from_value(json!({
            "ruleset_digest": digest,
            "sources": []
        }))
        .expect("最小 yara 任务");
        assert!(!minimal.compile_only);
        // 带 yara 的 task 同样严格。
        roundtrip_and_reject_unknown(&Task {
            yara: Some(sample),
            ..task()
        });
        // task 的 Debug 不输出 YARA 源码。
        let shown = format!(
            "{:?}",
            Task {
                yara: Some(YaraTask {
                    ruleset_digest: digest.clone(),
                    sources: vec![YaraSource {
                        index: 0,
                        source:
                            "rule secret_marker { strings: $a = \"do-not-print\" condition: $a }"
                                .into(),
                    }],
                    compile_only: false,
                }),
                ..task()
            }
        );
        assert!(!shown.contains("do-not-print"), "{shown}");
        assert!(shown.contains("yara: Some((1, false))"), "{shown}");
    }

    // REQ: EXT-003（classified 帧只回下标、错误代码与行号，ADR-0039 D92 第 2 点）
    #[test]
    fn ext_003_classified_frame_carries_only_indices_codes_and_lines() {
        let classified = Classified {
            hits: vec![0, 3],
            errors: vec![YaraCompileError {
                index: 1,
                code: YaraErrorCode::ModuleNotAllowed,
                line: Some(2),
            }],
        };
        roundtrip_and_reject_unknown(&classified);
        let value = serde_json::to_value(&classified).expect("序列化");
        assert_eq!(
            value,
            json!({
                "hits": [0, 3],
                "errors": [{ "index": 1, "code": "module_not_allowed", "line": 2 }]
            })
        );
        let minimal: Classified = serde_json::from_value(json!({ "hits": [] })).expect("最小结果");
        assert!(minimal.errors.is_empty());
        for (code, name) in [
            (YaraErrorCode::Syntax, "syntax"),
            (YaraErrorCode::UnknownIdentifier, "unknown_identifier"),
            (YaraErrorCode::ModuleNotAllowed, "module_not_allowed"),
            (YaraErrorCode::TooComplex, "too_complex"),
            (YaraErrorCode::Unsupported, "unsupported"),
            (YaraErrorCode::Other, "other"),
        ] {
            assert_eq!(serde_json::to_value(code).expect("序列化"), json!(name));
        }
        assert_eq!(FrameKind::Classified.as_u8(), 0x0E);
        assert_eq!(
            FrameKind::Classified.direction(),
            FrameDirection::WorkerToCore
        );
        assert_eq!(FrameKind::Classified.contract(), Some("worker.classified"));
        // 命中下标有上限（与源码条数一致），拒绝负数。
        assert!(rejects::<Classified>(json!({ "hits": [-1] })));
        assert!(rejects::<Classified>(json!({ "hits": [0], "extra": 1 })));
    }

    #[test]
    fn sbx_006_candidate_passwords_are_bounded_in_count_and_size() {
        assert_eq!(PASSWORD_CANDIDATES_MAX, 32);
        assert_eq!(PASSWORD_MAX_BYTES, 256);
        assert!(passwords_are_valid(&[]));
        assert!(passwords_are_valid(&["a".into()]));
        let full: Vec<String> = (0..32).map(|_| "p".into()).collect();
        assert!(passwords_are_valid(&full));
        let over: Vec<String> = (0..33).map(|_| "p".into()).collect();
        assert!(!passwords_are_valid(&over), "至多 32 个");
        // 上限按字节：256 个 ASCII 字符可以，257 个不行；85 个汉字（255 字节）可以，86 个（258 字节）不行。
        assert!(passwords_are_valid(&["a".repeat(256)]));
        assert!(!passwords_are_valid(&["a".repeat(257)]));
        assert!(passwords_are_valid(&["口".repeat(85)]));
        assert!(!passwords_are_valid(&["口".repeat(86)]));
        assert!(!passwords_are_valid(&[String::new()]), "空串不是口令");
        // 没有 passwords 字段的老形态可读；None 不输出。
        let mut value = serde_json::to_value(task()).expect("序列化");
        value.as_object_mut().expect("对象").remove("passwords");
        let back: Task = serde_json::from_value(value).expect("没有 passwords 也能读");
        assert!(back.passwords.is_none());
        assert!(
            serde_json::to_value(&back)
                .expect("序列化")
                .get("passwords")
                .is_none()
        );
        // Schema 写着同样的上限。
        let schema = crate::find_contract("worker.task")
            .expect("已登记")
            .schema();
        assert_eq!(schema["properties"]["passwords"]["maxItems"], 32);
        assert_eq!(schema["properties"]["passwords"]["items"]["maxLength"], 256);
        assert_eq!(schema["properties"]["passwords"]["items"]["minLength"], 1);
    }

    #[test]
    fn sbx_006_child_header_hash_is_optional_and_done_reports_the_password_index() {
        let with: ChildHeader =
            serde_json::from_value(json!({ "index": 0, "size": 3, "sha256": SHA }))
                .expect("带哈希");
        let without: ChildHeader =
            serde_json::from_value(json!({ "index": 0, "size": 3 })).expect("不带哈希");
        assert_eq!(with.sha256.as_deref(), Some(SHA));
        assert_eq!(without.sha256, None);
        let value = serde_json::to_value(&without).expect("序列化");
        assert!(value.get("sha256").is_none(), "没有哈希时不输出");
        let schema = crate::find_contract("worker.child")
            .expect("已登记")
            .schema();
        assert_eq!(
            schema["properties"]["sha256"]["type"],
            json!(["string", "null"])
        );
        // 形状由核心在收帧时检查（十六进制的 64 位），反序列化只管类型。
        assert_eq!(schema["properties"]["sha256"]["pattern"], "^[0-9a-f]{64}$");
        assert!(
            !schema["required"]
                .as_array()
                .expect("required")
                .contains(&json!("sha256")),
            "sha256 不再是必填"
        );

        // done.password_index：可选；没有时切片 4 的最小 done 照样可读。
        let mut value = serde_json::to_value(done()).expect("序列化");
        assert!(value.get("password_index").is_none());
        value["password_index"] = json!(2);
        let back: Done = serde_json::from_value(value.clone()).expect("带下标");
        assert_eq!(back.password_index, Some(2));
        assert_eq!(
            serde_json::to_value(&back).expect("序列化")["password_index"],
            2
        );
        value["password_index"] = json!(-1);
        assert!(rejects::<Done>(value), "下标非负");
        value = serde_json::to_value(done()).expect("序列化");
        value["password"] = json!("x");
        assert!(rejects::<Done>(value), "done 里绝没有口令本身");
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_attempt_results_and_reasons_use_the_spec_names() {
        fn lit<T: Serialize>(value: T) -> String {
            serde_json::to_value(value)
                .expect("序列化")
                .as_str()
                .expect("字符串")
                .to_string()
        }
        let results: Vec<String> = [
            AttemptResult::Done,
            AttemptResult::Failed,
            AttemptResult::Unsupported,
            AttemptResult::Blocked,
            AttemptResult::Interrupted,
            AttemptResult::Redirected,
        ]
        .into_iter()
        .map(lit)
        .collect();
        assert_eq!(
            results,
            [
                "done",
                "failed",
                "unsupported",
                "blocked",
                "interrupted",
                "redirected"
            ]
        );
        let all = [
            (Reason::Crashed, "crashed", true, false),
            (Reason::Internal, "internal", true, false),
            (Reason::Locked, "locked", true, false),
            (Reason::InsufficientSpace, "insufficient_space", true, false),
            (Reason::Timeout, "timeout", false, false),
            (Reason::MemoryLimit, "memory_limit", false, false),
            (Reason::OutputLimit, "output_limit", false, false),
            (
                Reason::ProtocolViolation,
                "protocol_violation",
                false,
                false,
            ),
            (Reason::SchemaInvalid, "schema_invalid", false, false),
            (Reason::ArchiveLimit, "archive_limit", false, false),
            (Reason::SandboxViolation, "sandbox_violation", false, false),
            (Reason::ParseError, "parse_error", false, false),
            (Reason::Integrity, "integrity", false, false),
            (
                Reason::SandboxUnavailable,
                "sandbox_unavailable",
                false,
                true,
            ),
            (
                Reason::LocationUnprotected,
                "location_unprotected",
                false,
                true,
            ),
            (Reason::WorkerUnavailable, "worker_unavailable", false, true),
            (Reason::Interrupted, "interrupted", false, false),
            (Reason::YaraCompile, "yara_compile", false, false),
        ];
        for (reason, name, retryable, run_level) in all {
            assert_eq!(lit(reason), name);
            assert_eq!(reason.is_retryable(), retryable, "{name}");
            assert_eq!(reason.is_run_level(), run_level, "{name}");
            assert_eq!(
                serde_json::from_value::<Reason>(json!(name)).expect("反序列化"),
                reason
            );
        }
    }

    // REQ: SBX-004
    #[test]
    fn sbx_004_missing_codes_follow_the_spec_and_sort_required_first() {
        let codes = [
            (Missing::W, "w"),
            (Missing::N, "n"),
            (Missing::P, "p"),
            (Missing::K, "k"),
            (Missing::D, "d"),
            (Missing::H, "h"),
            (Missing::S, "s"),
            (Missing::R, "r"),
            (Missing::FReadWide, "f_read_wide"),
            (Missing::FLockOnly, "f_lock_only"),
            (Missing::FNone, "f_none"),
            (Missing::Win32k, "win32k"),
            (Missing::DynamicCode, "dynamic_code"),
            (Missing::StrictHandle, "strict_handle"),
            (Missing::ExtensionPoint, "extension_point"),
            (Missing::Font, "font"),
            (Missing::ImageRemote, "image_remote"),
            (Missing::ImageLowIl, "image_low_il"),
            (Missing::Aslr, "aslr"),
            (Missing::HeapTerminate, "heap_terminate"),
            (Missing::Cfg, "cfg"),
            (Missing::Cet, "cet"),
            (Missing::ProcDacl, "proc_dacl"),
            (Missing::JobDie, "job_die"),
            (Missing::ErrorMode, "error_mode"),
            (Missing::Cgroup, "cgroup"),
            (Missing::Pidfd, "pidfd"),
            (Missing::LandlockNet, "landlock_net"),
            (Missing::LandlockScope, "landlock_scope"),
        ];
        for (index, (code, name)) in codes.iter().enumerate() {
            assert_eq!(serde_json::to_value(code).expect("序列化"), json!(name));
            assert_eq!(code.is_required(), index < 8, "{name}");
            if index > 0 {
                assert!(codes[index - 1].0 < *code, "有序列表：{name}");
            }
        }
        let record_only: Vec<&str> = codes
            .iter()
            .filter(|(code, _)| code.is_record_only())
            .map(|(_, name)| *name)
            .collect();
        assert_eq!(
            record_only,
            ["cgroup", "pidfd", "landlock_net", "landlock_scope"]
        );
    }

    #[test]
    fn sbx_006_test_kinds_are_shaped_and_distinct_from_selfcheck() {
        let kind = WorkerKind::Test(TestKind::new("test_echo").expect("合格"));
        assert_eq!(
            serde_json::to_value(&kind).expect("序列化"),
            json!("test_echo")
        );
        assert_eq!(kind.as_str(), "test_echo");
        assert_eq!(
            serde_json::from_value::<WorkerKind>(json!("test_echo")).expect("反序列化"),
            kind
        );
        assert_eq!(
            serde_json::from_value::<WorkerKind>(json!("selfcheck")).expect("反序列化"),
            WorkerKind::Selfcheck
        );
        let longest = format!("test_{}", "a".repeat(59));
        assert!(TestKind::new(longest.as_str()).is_ok());
        for bad in [
            "test_",
            "Test_echo",
            "test_Echo",
            "test-echo",
            "echo",
            "selfcheck",
            "test_é",
            &format!("test_{}", "a".repeat(60)),
        ] {
            assert!(TestKind::new(bad).is_err(), "{bad}");
            if bad != "selfcheck" {
                assert!(
                    serde_json::from_value::<WorkerKind>(json!(bad)).is_err(),
                    "{bad}"
                );
            }
        }
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_reserved_exit_codes_are_fixed_distinct_and_safe() {
        use exit_code::*;
        let mut sorted = ALL;
        sorted.sort_unstable();
        assert_eq!(sorted, ALL, "按数值排序");
        for pair in ALL.windows(2) {
            assert!(pair[0] < pair[1], "互不相同");
        }
        for code in ALL {
            assert!((80..=99).contains(&code), "{code}");
            assert!(![0, 1, 2, 3, 101].contains(&code));
            assert!(!(64..=78).contains(&code) && code < 126);
        }
        // hello 之前的自检码连续编号，网络自检是最后一步。
        let checks: Vec<i32> = ALL
            .into_iter()
            .filter(|code| is_self_check(*code))
            .collect();
        assert_eq!(
            checks,
            (SELF_CHECK_FIRST..=SELF_CHECK_LAST).collect::<Vec<_>>()
        );
        assert_eq!(SELF_CHECK_FIRST, HARDEN_FAILED);
        assert_eq!(SELF_CHECK_LAST, NET_CHECK_FAILED);
        assert!(!is_self_check(PANIC) && !is_self_check(ALLOC_FAILED));
        assert_eq!((PANIC, ALLOC_FAILED, NET_CHECK_FAILED), (98, 99, 90));
    }

    #[test]
    fn sbx_006_net_check_target_is_test_net_1_port_9() {
        assert_eq!(NET_CHECK_TARGET, (Ipv4Addr::new(192, 0, 2, 1), 9));
        assert!(NET_CHECK_TARGET.0.is_documentation());
        assert_eq!(NET_CHECK_TIMEOUT_MS, 1000);
    }

    #[test]
    fn sbx_006_schemas_carry_the_wire_bounds() {
        let read = crate::find_contract("worker.read")
            .expect("已登记")
            .schema();
        assert_eq!(read["properties"]["len"]["minimum"], 1);
        assert_eq!(read["properties"]["len"]["maximum"], MAX_READ_BYTES);
        assert_eq!(read["additionalProperties"], false);
        let probe = crate::find_contract("worker.probe")
            .expect("已登记")
            .schema();
        assert_eq!(probe["properties"]["roots"]["maxItems"], PROBE_MAX_ROOTS);
        assert_eq!(probe["properties"]["roots"]["minItems"], 1);
        let task = crate::find_contract("worker.task")
            .expect("已登记")
            .schema();
        let hint = task["properties"]["format_hint"].to_string();
        assert!(hint.contains("^[a-z0-9]{1,16}$"), "{hint}");
        assert_eq!(FORMAT_HINT_MAX_LEN, 16);
        assert_eq!(PROBE_ROOT_MAX_UTF16, 32_767);
        let hello = crate::find_contract("worker.hello")
            .expect("已登记")
            .schema();
        assert_eq!(hello["properties"]["landlock_abi"]["maximum"], 255);
    }
}
