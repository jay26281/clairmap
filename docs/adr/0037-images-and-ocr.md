# ADR-0037 切片 6：图片解析、本地 OCR 与二维码

- 状态：已接受（用户 2026-12-05 同意 S1–S6 全按建议开工）
- 日期：2026-12-05
- 决策编号：D71–D80
- 相关需求：PRS-003、PRS-009、PRS-010、PRS-012、PRS-014、PLT-011、SBX-001、SBX-002、SBX-005、SBX-006、ARC-010、NFR-003

## 背景

切片 5 交付了压缩包展开、子文件血缘与一批 Rust 解析器（ADR-0036）。库里的图片（png、jpg、bmp、gif、tiff、webp）现在记为“暂不支持”：`MagicFamily` 已能识别这六种，但分派表里没有登记，因为还没有能处理它们的种类。工作簿、邮件、mht、ofd、vsdx 回传的 `embedded_image` 子文件也同样落在“暂不支持”。

本切片按路线做：图片解析器、本地 OCR（PRS-009）、二维码解码（PRS-014 的二维码部分，ADR-0036 D70 定在本切片），以及已有容器回传的嵌入图片的 OCR（PRS-010 的一部分）。docx、pptx、PDF 的嵌入图片与 PDF 无文本层页的整页 OCR 在切片 7（Python 解析器所在的切片），PRS-010 的验收随切片 7 完成。

已有约定里与本切片直接相关的：

- 技术栈（D4、ADR-0004）与需求 PRS-009、附录 B 写的是“PP-OCR 系列模型 + ONNX Runtime”；附录 B 图片一行写“Rust（ONNX Runtime，与 Python 版 PP-OCR 用同一模型）”。
- 沙箱（ADR-0034、sandbox.md）：每个文档一个 worker 进程；种类在同一个可执行文件里；“可锁死”的种类先预加载、再上 Landlock 与三层 seccomp，然后才发 `hello`；Landlock 之前不得起线程；seccomp 白名单里没有 `sched_getaffinity`、`uname`、`lseek`、`ioctl`、`rseq` 等。Linux 上 worker 是静态 musl。“glibc 或 C 库类种类（PDFium、ONNX、Python）的构建方式随首个这类解析器所在的切片定”，本切片是第一个要用 ONNX 的切片。
- 限额（D44）：内存 2048 MB，时限 300 秒基数加每 MiB 1 秒、上限 4 小时，输出 256 MB，worker 数自动、不超过 4；“OCR 的时限随 OCR 切片另定：扫描件体积小、页数多，按字节计时不合适”。ADR-0034 的遗留问题：“OCR 结果缓存放在哪、嵌入图片的 OCR 怎么回到核心（PRS-009、PRS-010）”。
- IR（ir.md）：已有 `image` 块（`width`、`height`）、`text_line`、`origin = ocr`、`confidence`、`bbox`（图片用 `px`）、质量标记 `ocr_applied`；图片的映射是“一个 `image` 块，OCR 文字行为 `text_line` 子块”。
- D61：子文件按内容哈希去重，同一内容只成一个文档、只解析一次，其余只追加出处。
- 配置键 `ocr.enabled`（缺省 true）已存在；`import --no-ocr` 写在命令规格里“随解析加入”。

### 本环境做过的技术验证（2026-12-05，临时程序，不进仓库）

| 编号 | 验证内容 | 结果 |
|---|---|---|
| V1 | 工作区按 glibc 目标构建（含从源码编 OpenSSL） | 4 核 4 分 42 秒编完 |
| V2 | 按 musl 构建 worker | 本环境下载不到 Zig 0.17.1（ziglang.org 被代理拒绝），UnRAR 编不了，**完整的 `cargo xtask ci` 在本环境跑不全**，musl worker 相关部分要在 Linux 测试机或主会话里跑 |
| V3 | 纯 Rust 推理库 tract 加载 PP-OCRv6 | 失败：检测模型里带动态维度的 Resize 推不出形状；要固定输入尺寸才能用，不考虑 |
| V4 | 纯 Rust 推理库 rten 0.28（MIT / Apache-2.0）直接加载 `.onnx` 跑 PP-OCRv6 small 检测 + 识别 | 跑通。检测输出与 ONNX Runtime 1.x 最大绝对误差 2.9e-5，二值化后 522,240 个像素无一不同；中英文行识别正确（错误来自验证程序粗糙的框裁剪，不是模型） |
| V5 | 速度（同一台 4 核机，960×544 检测、48×2400 识别 40 次） | 4 线程：检测 rten 296 ms / ORT 179 ms，识别 rten 4.84 s / ORT 2.36 s；1 线程：检测 0.91 s / 0.60 s，识别 12.6 s / 8.2 s。**rten 慢约 1.5–2 倍** |
| V6 | rten 按静态 musl 构建（rust-lld、link-self-contained，带 image、rqrr、rxing） | 成功，可执行文件 9.5 MB（未 strip）；检测 318–339 ms，识别 5.85 s（4 线程）/ 13.9 s（1 线程），比 glibc 慢 10–20%（musl 的 malloc）；模型加载 52–77 ms；2560×1440、40 行的截图峰值内存约 128 MB、整张 4.7 s（4 线程）/ 9.9 s（1 线程） |
| V7 | strace 看 rten 推理用到的系统调用 | 基本在现有白名单内（mmap 系、futex、clone 带 CLONE_THREAD、sched_yield、prctl PR_SET_NAME、gettid 等）；另有三处要处理：启动时读 `/proc/cpuinfo`（锁死后会被拒，须能降级）、双线性缩放里调 `std::thread::available_parallelism()`（即 `sched_getaffinity`，不在白名单，会 SIGSYS）、全局线程池用 `num_cpus`（同上）。解决办法见 D74 |
| V8 | PP-OCRv3（更小）对比 | 检测更快（大图 201 ms），但丢空格、准确率明显差 |
| V9 | 二维码：rqrr（MIT / Apache-2.0）与 rxing（Apache-2.0，ZXing 移植） | rqrr 两个样本都解对，6–9 ms；rxing 缺省调用没解出（要调参数，没深究）。微信小程序的圆形“太阳码”是私有编码，开源库都解不了 |

ONNX Runtime 这条路的问题：它是 C++ 库，没有官方 musl 构建，要么用 Zig 从源码编（cmake、依赖多，本环境做不了验证），要么让这个种类改成动态链接 glibc 的 worker（sandbox.md 4.7.5 列的 rseq、set_robust_list、newfstatat 的元数据泄露等问题都要重新处理），而且它在建会话时就起线程，和“Landlock 之前不得起线程”冲突；ort crate 的预编译库下载地址本环境也连不上。

## 决策

### D71 图片种类与解析器（PRS-003、PRS-012）

1. worker 新增种类 `image`，解析器 `clairmap.image`，处理 png、jpg / jpeg、bmp、gif、tif / tiff、webp。`FAMILY_TABLE` 与 `EXTENSION_TABLE` 登记这六个族与扩展名，此前记为“暂不支持”的图片文档在下次 `parse run` 时按 D61 的版本规则重新入队（解析器版本从无到有）。
2. 单独成一个种类，理由是预加载的代价（模型约 31 MB、加载约 60 ms）与多线程，不是安全等级：它和 `text`、`container` 一样是 Rust、静态 musl、可锁死。
3. 解码用 `image` crate（只开这六种格式的 feature），设解码上限（`image::Limits`：最大宽高与最大分配）；GIF 取帧、TIFF 取页，每帧 / 每页一个 `image` 块，`locator.page` 从 1 起。
4. 图片自带的元数据：EXIF 里的拍摄时间、设备型号、GPS、软件，PNG 的 tEXt / iTXt，作为 `metadata` 块（★ 见取舍 S6）。GPS 坐标可能是敏感信息，只入库、不出现在日志。
5. 图片里的文字只来自 OCR；不做隐写分析。

### D72 推理引擎（PRS-009）

★ **用纯 Rust 的 rten 跑 ONNX 模型，不用 ONNX Runtime**（取舍 S1）。理由：

- 静态 musl、无 C/C++ 依赖，沿用现有构建与沙箱（V6、V7），不需要为 ONNX Runtime 新开一类 glibc worker、也不需要 Zig 编 C++；
- 输出与 ONNX Runtime 一致（V4），模型文件与 Python 版 PP-OCR 相同，PRS-009 要求的“与 Python 版用同一模型”仍然成立；
- 代价是慢约 1.5–2 倍（V5）。截图类图片单张几秒，可接受；大量扫描件时更明显，用缓存（D77）与多线程（D74）缓解。以后若速度成为瓶颈，推理部分在一个模块后面，可以换引擎而不改 IR。

这一条要改需求文字：PRS-009 的“ONNX Runtime”改为“ONNX 模型（推理引擎由 ADR-0037 定）”，附录 B 图片一行同改，需求清单升 v0.13，在附录 C 记明细；D4 的组件表同改。

### D73 模型、打包与 OCR 配置标识（PRS-009）

1. ★ 模型用 **PP-OCRv6 small**：检测 9.9 MB、识别 21.2 MB（多语种字典 18,710 字，中英文都在内）；方向分类 v2.0（0.6 MB）用于判断 180° 倒置的行（取舍 S2）。许可 Apache-2.0。
2. 模型文件随产品放在运行时目录（`runtime/ocr/`），文件名与 SHA-256 写在 worker 的源码常量里，worker 预加载时核对哈希，不符即拒绝启动该种类（`doctor` 报出）。字典从识别模型的 ONNX 元数据里读，不另放文件。
3. 构建与测试时模型从固定地址下载并核对哈希，缓存在 `target/` 之外的用户缓存目录；仓库不提交模型文件。下载地址与哈希写在 `xtask` 里，CI 与 `xtask` 的测试核对一致。
4. **OCR 配置标识**：由模型哈希、预处理与后处理参数版本拼成的短串（如 `ppocrv6s-1`），写进每个 OCR 结果的属性与解析记录，作为缓存键的一部分，也让结果可复现。改模型或参数即换标识。

### D74 沙箱内的运行方式（SBX-001、SBX-002、SBX-005）

1. 预加载：`image` 种类在锁死之前读入三份模型并建好推理图；之后上 Landlock 与 seccomp，再发 `hello`。锁死前不起线程。
2. 线程：锁死之后、处理第一个任务时，按 `task` 帧里核心给的线程数建一个显式线程池（rten 的 `ThreadPool::with_num_threads`），推理一律用这个池，不用 rten 的全局池。线程数由核心算：`max(1, 逻辑核数 ÷ worker 数)`，`image` 种类单个 worker 不超过 4。clone 带 CLONE_THREAD 已在白名单内。
3. V7 的三处：`/proc/cpuinfo` 读取在锁死后失败时 rten 回退到通用实现（要写测试确认是回退而不是报错；不行就在预加载阶段触发一次，让它在锁死前读完）；缩放与图像预处理自己写或调用不碰 `available_parallelism` 的路径，worker 进程里不调用 `available_parallelism` 与 `num_cpus`。**不为此给白名单加 `sched_getaffinity`**。逃逸测试矩阵（`cargo xtask sandbox-matrix`）加 `image` 种类。
4. 内存：2048 MB 的上限够用（V6 峰值约 128 MB）；像素上限见 D75。

### D75 图片的上限与时限（SBX-005、SBX-006，sandbox.md 第 11 节补充）

1. 安全上限（超出即拒绝，记 `truncated` 或失败）：单帧解码后不超过 1 亿像素；超过 5,000 万像素的先缩到 5,000 万像素再识别（检测本来就缩到长边 960）；GIF 最多处理前 100 帧、TIFF 最多 1,000 页，其余记 `truncated`；单张图 OCR 最多 2,000 行。
2. 小图标过滤（PRS-010）：短边小于 24 像素或面积小于 4,096 像素的图不做 OCR，只产出 `image` 块，属性 `ocr = skipped_small`。
3. ★ 时限（取舍 S3）：沿用现有的“300 秒 + 每 MiB 1 秒”，**worker 自己按 `task` 帧给的截止时间分配 OCR**：快到截止时间时停止识别剩下的帧 / 页，已识别的照常回传，没识别的 `image` 块属性 `ocr = skipped_budget`，文档带 `partial_failure`。这样不用改协议、核心也不必知道页数。备选是协议加一个“按页延长时限”的帧（worker 报页数，核心按每页 N 秒延长，上限 4 小时），更准确但改协议。

### D76 IR 产出（PRS-009、PRS-014）

1. 每帧 / 每页一个 `image` 块（`width`、`height`，属性 `ocr_profile`、`ocr`：`done` / `skipped_small` / `skipped_disabled` / `skipped_budget`）；OCR 的每一行一个 `text_line` 子块：`origin = ocr`、`confidence`（行内各字符概率的均值）、`locator.bbox`（`unit = px`，原图坐标）。行的顺序按从上到下、从左到右；倒置的行先转正再识别。文档有 OCR 行时带 `ocr_applied`。
2. 后处理按 PaddleOCR 的做法：概率图二值化、最小外接矩形、按面积 / 周长外扩、透视裁剪；验证程序里的粗糙框只用于验证，不进产品。
3. 二维码：用 **rqrr** 在每帧上找码；每个码一个 `qr_code` 块（IR 契约只追加），`text` 为解码内容，`locator.bbox` 为码的位置，属性 `symbology = qr`。内容按类型识别出 url、群二维码等，留给切片 8 的抽取按 PRS-014 产出 url 与 chat_group 提及；本切片只保证解码正确。
4. ★ 微信小程序的圆形“太阳码”开源库解不了（V9），本切片不解码，只解标准二维码形式的小程序码（取舍 S4）。PRS-014 的“小程序码得 url”加注记：限标准二维码。

### D77 缓存与 `--no-ocr`（PRS-009）

1. ★ 缓存（取舍 S5）：本切片 **不另建 OCR 缓存表**。“按图片哈希缓存”由 D61 的内容去重承担：同一字节内容（独立图片或嵌入图片）只成一个文档、只识别一次。会重复识别的情况只剩“解析器版本升级后的重解析”和切片 7 的 PDF 页面渲染图；缓存表（键为内容哈希 + OCR 配置标识，L 类、本机、不同步、不跨项目）随切片 7 建，那时才有渲染图这类“同图不同字节”的需求。
2. `ocr.enabled = false` 或 `import --no-ocr` / `parse run --no-ocr`：图片照常解析（尺寸、元数据、二维码），`image` 块的 `ocr = skipped_disabled`，文档不带 `ocr_applied`。之后 `parse run --ocr-pending` 只把这类文档重新入队做 OCR（重解析不改文档 ID，块 ID 按 locator 计算，已有块不变、只新增 `text_line`）。
3. 进度：`parse run` 已有的进度里，OCR 的文档按页 / 帧计数显示。

### D78 嵌入图片（PRS-010 的一部分）

1. 切片 5 的容器（工作簿、eml / msg / mht、ofd、vsdx）回传的 `embedded_image` 子文件本切片起由 `clairmap.image` 解析，自动得到 OCR 与二维码。
2. 挂在所在位置：父文档里对应的块（单元格区域、邮件正文、页）加一个 `image` 块，属性 `child_sha256` 指向子文档内容哈希，预览与检索能从父文档跳到子文档的 OCR 文字。这要给这几个容器解析器补出 `image` 占位块（IR 契约只追加属性）。
3. docx、pptx、PDF、老版 Office 与 WPS 的嵌入图片随切片 7；PRS-010 的验收样本（docx、pptx、pdf）在切片 7 验收。本切片验收 xlsx 与 eml 里的截图。

### D79 命令、配置与自检（PLT-011）

1. `import` 与 `parse run` 加 `--no-ocr`；`parse run` 加 `--ocr-pending`。
2. 配置：沿用 `ocr.enabled`；新增 `ocr.threads`（缺省 `auto`，即 D74 的算法，可设 1–16）。
3. `doctor` 的 OCR 组件：模型文件是否在、哈希是否对、`image` 种类能否预加载并锁死、OCR 配置标识；异常项附修复建议。
4. `doc show` 对图片显示尺寸、OCR 行数与是否跳过（及原因）、二维码内容。

### D80 测试、评测与验收

1. 单元测试：预处理、后处理、CTC 解码、二维码，用仓库内生成的小样本（英文与数字可在 Linux 上生成）。
2. 准确率评测：`cargo xtask eval-parse` 加 OCR 指标（字符准确率 = 1 − 编辑距离 / 真值字符数），真值用测试数据工具包 manifest 的 `ocr_text`。**中文样本只能在 Windows 上生成**（工具包在 Linux 上画占位方框），所以中文的基线要在主会话跑。按 D50，PRS-009 的“目标值待定”在首次基线后请用户定。
3. 沙箱：逃逸测试矩阵加 `image`；畸形图片（截断、超大尺寸声明、解码炸弹、畸形 GIF / TIFF）的变异测试，确认被拒绝、主进程不受影响；锁死后的系统调用测试（V7 的三处）。
4. 断网可用：OCR 全程不联网，由沙箱保证并有测试。
5. 验收归属：PRS-009 在本切片（准确率的目标值待用户定）；PRS-014 的二维码样本解码在本切片；PRS-010 在切片 7；PLT-011 的 OCR 组件在本切片。

## 实施计划

1. 引擎与模型：推理模块（rten）、模型下载与哈希核对（xtask）、OCR 配置标识；锁死后系统调用的测试。
2. `image` 种类：解码、上限、帧 / 页、元数据、二维码、OCR 流程、时间预算；分派表登记。
3. IR 与核心：`qr_code` 块与新属性、`ocr` 状态、`--no-ocr` / `--ocr-pending`、`ocr.threads`、线程数下发、`doc show`、`doctor`。
4. 嵌入图片挂位置（D78 第 2 点）。
5. 测试、评测、文档：sandbox.md、ir.md、command-api.md、需求清单 v0.13、M1 验收清单、CHANGELOG。

## 后果

- 正面：不引入 C/C++ 依赖，worker 仍是一个静态可执行文件、仍可锁死；OCR 在现有沙箱底线内运行。
- 负面：推理比 ONNX Runtime 慢约 1.5–2 倍；可执行文件增大约 5–8 MB；运行时目录多约 32 MB 模型文件。
- 需求文字要改（PRS-009、附录 B、D4 组件表），需求清单升 v0.13。
- 本环境跑不全 `cargo xtask ci`（缺 Zig），musl worker 与 Windows 上的构建、中文 OCR 基线要在 Linux 测试机或主会话补验。
- 后续：切片 7 建 OCR 缓存表、PDF 整页 OCR、docx / pptx 嵌入图片；GPU / 更快的引擎按需再议。

## 带 ★ 的取舍（请用户拍板）

| 编号 | 问题 | 建议 | 备选 |
|---|---|---|---|
| S1 | 推理引擎 | rten（纯 Rust，静态 musl，沙箱不变，慢 1.5–2 倍），改 PRS-009 与附录 B 的文字 | ONNX Runtime：快，但要新开一类 glibc worker 或用 Zig 从源码编 C++，并重新处理沙箱（线程、系统调用）；需求文字不用改 |
| S2 | 模型 | PP-OCRv6 small（约 31 MB，准确率好） | PP-OCRv5 / v4 mobile（更小更快，本环境下载不到、未验证）；v3（快但明显差，V8） |
| S3 | OCR 的时限 | 沿用现有时限，worker 按截止时间自己分配，来不及的页标记跳过 | 协议加“按页延长时限”的帧 |
| S4 | 小程序太阳码 | 不解码，只解标准二维码；PRS-014 加注记 | 另找私有方案（没有可用的开源实现） |
| S5 | OCR 缓存 | 本切片靠 D61 的内容去重，缓存表随切片 7 建 | 本切片就建缓存表 |
| S6 | 图片元数据 | 提取 EXIF（含 GPS）与 PNG 文本块作为 `metadata`（加 kamadak-exif，BSD-2-Clause） | 本切片不做元数据 |

## 实现回写（2026-12-05）

切片 6 实现完成后的核对。只列与原稿不同、原稿没写到或实现时定下的地方；决策正文不改。

1. **模型加载关掉图优化（D74 第 1 点）**：rten 默认在加载时做图优化（常量折叠），而这一步会取它的全局线程池；全局池按物理核数建线程、读 `/proc/cpuinfo`、调 `sched_getaffinity`，既违反“锁死前不起线程”，锁死后也会被 seccomp 拒绝。所以预加载用 `ModelOptions::with_all_ops().enable_optimization(false)`，推理一律经 `RunOptions::with_thread_pool` 用任务里建的显式池，从不碰全局池；代价约慢 10–25%。模型里的 Resize 全是最近邻，不会走到调用 `available_parallelism` 的双线性分支（`crates/clairmap-worker/src/kinds/image/ocr/mod.rs`）。白名单没有加系统调用。
2. **模型缺失或哈希不符时降级，而不是拒绝启动种类（偏离 D73 第 2 点）**：拒绝启动会让所有图片解析失败（连尺寸、元数据、二维码都没有）。实现改为照常解析，`image` 块的 `ocr` 记新值 `skipped_unavailable`，文档带新质量标记 `ocr_skipped`（与 `skipped_disabled` 共用），`doctor` 报模型问题；`parse run --ocr-pending` 按 `ocr_skipped` 重新入队，补好模型后可补做。
3. **时间预算（D75 第 3 点）**：核心在 `task` 帧里下发 `ocr.budget_ms` = 任务墙钟时限减去余量（时限的十分之一，至少 10 秒、至多 60 秒；时限不到 20 秒时取一半），余量留给 worker 发完已有的块、核心落库（`infra/sandbox/pool.rs` 的 `ocr_budget_ms`）。worker 用 `std::time::Instant` 计时：Linux 上 `clock_gettime` 走 vDSO，不进内核，所以白名单不用加它（sandbox.md 已把它列在“不放行”里）。风险：在不提供 vDSO 的内核上计时会被 seccomp 拒绝而结束 worker；主流发行版都提供，暂不处理，真实沙箱里的测试守住这一点。
4. **检测的切块与上限（D76 第 2 点）**：竖长的图（长截图）切成高宽比不超过 2:1、互相重叠 15% 的块分别检测，再合并回原图坐标；每块缩放到短边不小于 736、长边不超过 1600，横幅不切、长边放宽到 4096。后处理参数沿用 RapidOCR 的缺省（二值化阈值 0.3、框阈值 0.5、外扩比 1.6、每块至多 1,000 个候选），识别时行高 48、宽 320–3200、每批 6 行，行置信度低于 0.5 的丢弃，方向分类置信度 > 0.9 才转正。
5. **解码细节**：JPEG / TIFF 等带 EXIF 方向的先按方向转正再识别；带透明通道的图合成到白底（直接转 RGB 会变黑底，黑字看不见）；GIF 中与之前某帧像素完全相同的帧不重复识别（记 `done`、没有子块）；解码器的单次分配上限 768 MiB、TIFF IFD 的值至多 4 MiB。
6. **二维码（D76 第 3 点）**：每帧超过 800 万像素时先缩小再找码；每帧至多 32 个码、每个码内容至多 8 KiB；内容不是 UTF-8 时按 GB18030 解，经 `kinds/text/encoding.rs`（R12：`encoding_rs` 只在那里出现）。
7. **`ocr.threads` 的写法（偏离 D79 第 2 点）**：配置里用整数，0 表示自动（原稿写字符串 `auto`），范围 0–16；自动值按 D74 第 2 点算，至多 4（`OcrConfig::effective_threads`）。这样配置文件的类型一致，校验更简单。
8. **模型清单的位置（D73 第 2、3 点）**：文件名、SHA-256、大小上限与配置标识 `ppocrv6s-1` 放在 `clairmap-contracts` 的 `ocr` 模块，worker、`doctor` 与 xtask 共用一张表，不再各写一份。
9. **模型的获取（偏离 D73 第 3 点）**：没有让构建或 xtask 自动下载到用户缓存目录。改为一个安装脚本 `.github/scripts/install-ocr-models.sh`：从 PyPI 下载 RapidOCR 3.10.0 的 wheel（固定地址与 SHA-256），从中取出三份模型、逐个核对哈希，放进目录并通过环境变量 `CLAIRMAP_OCR_MODELS` 指给测试；CI 只在 Linux 上执行这一步。`cargo xtask ci` 在设了 `CLAIRMAP_OCR_MODELS` 时先核对三份模型的哈希，没设就打印一行后跳过（依赖真模型的测试同样跳过）。xtask 的测试核对脚本里的地址、哈希、顺序与登记表一致，且脚本不调用 pip 或 Python。这样构建不联网、产物不依赖下载，取模型这一步是显式的。产品发布时模型如何随包，留到打包切片。
10. **`doctor` 的 OCR 部分（D79 第 3 点）**：新增四个代码：`OCR_STATUS`（信息：配置标识与线程数）、`OCR_MODEL_MISSING`、`OCR_MODEL_MISMATCH`（警告：只让 OCR 不可用）、`OCR_KIND_UNAVAILABLE`（错误：`image` 种类在沙箱里起不来，图片会解析失败）。`image` 种类的试启动只到 `hello`、不发任务；沙箱自检已失败时不再试，免得同一原因报两遍；配置关掉 OCR 时不报模型问题。报告里另有 `ocr` 一节。
11. **`doc show` 的坐标**：命令层的定位文本 `LocatorText` 加 `bbox`（取整的 `[x, y, 宽, 高]`），二维码与 OCR 行可以显示位置。
12. **嵌入图片的占位块（D78 第 2 点）**：xlsx 的图片按 drawing 的锚点挂到对应工作表（xlsb 与 xls 没做，与切片 5 的已知限制一致）；邮件（eml / msg / mht）的图片挂在对应附件 / 内嵌成员的块之后；OFD 按页面里的 `ImageObject` 引用的资源挂到对应页；Visio 按页面里 `ForeignData` 形状引用的 `visio/media/` 图片挂到对应页，隐藏形状的占位块带 `hidden`。占位块是 `image` 块，没有尺寸与 OCR 属性，只有 `child_sha256`（子文档的内容哈希），同一内容只成一个子文档。
13. **测试与评测（D80）**：`cargo xtask eval-parse` 加 `--ocr-models <目录>`，按扩展名把图片交给 `image` 种类，按 manifest 的 `ocr_text` 计字符准确率（1 − 编辑距离 / 真值字符数，单个文件的距离不超过真值长度，比较至多 2 万字），报告里加一节按格式的准确率与最低的 10 个文件。D59 的“完全成功”口径里 `ocr_applied` 不扣分（用户 2026-12-05 定：它只说明文字来自识别，识别好坏看字符准确率）。在 Linux 上评测图片必须用 musl 构建的 worker（`target/x86_64-unknown-linux-musl/…/clairmap-worker`）：glibc 调试构建的 worker 处理图片时被信号结束：OCR 推理要建线程池，glibc 一建线程就因 `rseq` 被 seccomp 以 SIGSYS 结束（规范第 4.7.3 节的已知限制；产品形态是 musl worker）。所以真实沙箱里的图片测试在 glibc 构建上不拷模型、只核对降级，识别只在 musl 构建上核对。沙箱方面：真实沙箱里跑完一张图的测试（预加载、锁死后建线程池、计时，全程无 seccomp 违规）；畸形图片的变异测试（截断、超大尺寸声明、零值解码炸弹、500 帧的 GIF、IFD 成环的 TIFF、坏 WebP 等种子加随机变异，每轮 120 个）确认只会被拒绝或失败、不崩核心。逃逸测试矩阵本身用测试种类，所有种类的 seccomp 与 Landlock 规则相同，所以没有为 `image` 另开一列；`doctor` 的试启动另外覆盖它能否在沙箱里起来。
14. **调试构建的优化级别**：`Cargo.toml` 给 rten 系列、`image`、`png`、`zune-jpeg`、`rqrr` 在调试构建里开 `opt-level = 3`，否则用真模型的测试一张小图要一分多钟；只影响调试构建。
15. **V2 已解决（Zig）**：用户把 Zig 0.17.1 分片上传后，本环境可以编 musl worker（含 UnRAR），`cargo xtask ci` 能跑全（见验收清单）。Windows 上的构建与中文 OCR 基线仍要在主会话补验。
16. **Windows 补验与中文基线（2026-12-05）**：Windows 10 22H2、MSVC 构建上 `cargo xtask ci` 通过；设了模型时 `prs_009_recognizes_fixture_lines_with_real_models` 与命令层的 `prs_009_no_ocr_then_ocr_pending_recognizes_the_image_later`（真实 LPAC 沙箱里补做 OCR）都通过。`cargo xtask eval-parse` 原来在 Windows 上全部失败——它用标准库直接起 worker，过不了 worker 的句柄自检（只放行三根标准句柄，句柄白名单要在创建进程时施加），以 87 退出；改为 Windows 上先把 worker 拷进运行时目录、用 `grant_runtime_dir` 授读权限，再像核心一样经 `clairmap_platform::sandbox::launch` 启动（环境白名单与核心相同，capability 名用评测自己的）。报告的 OCR 一节加“按字符类别”的准确率（中文 = CJK 统一表意文字，两侧都只留这一类字符再比）。基线：仓库里 Windows 生成的语料（中文正常渲染），133 张独立图片合计字符准确率 91.5%，中文 93.0%、其余 92.3%；按格式 tif 98.8%、bmp 97.6%、jpg 94.7%、png 91.4%、gif 85.6%、webp 64.3%（webp 的 12 张全是深色监控大屏，小号低对比度的浅色字，是画面内容拖低的）。解析成功率与 Linux 相同（93.7% / 99.2%）。此前 Linux 上的 65.9% 作废（那次的语料把中文画成了方框）。准确率目标：用户 2026-12-05 定为合计与中文字符准确率都 ≥ 90%（记在 D80），基线达标；`eval-parse` 的报告据此给出判定。
