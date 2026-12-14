# ADR-0027 可同步数据的存储约定：元数据列、HLC 编码、表类别与模块前缀、按模块迁移

- 状态：已接受
- 日期：2026-11-29
- 决策编号：D24
- 相关需求：ARC-009、ARC-005、PLT-006、PRJ-001、PRJ-002、PRJ-004、PRJ-005、SEC-011、LOG-008、NFR-005、NFR-006
- 补充：ADR-0010、ADR-0011、ADR-0019

## 背景

sync.md 已规定：主键全局唯一或确定性、每条可同步记录带 created_by / created_at / updated_at / deleted、HLC 的结构与算法、决定写操作日志。M1 开始写数据库之前还缺：这些字段在 SQLite 里怎么存、哪些表算「可同步」、记录 ID 逐表怎么生成、各模块的表怎么划分与迁移、项目身份存哪里。M1 之后再改存储形态需要重写大表，M4 同步也依赖这些约定。

## 决策

1. **表类别**：每张表登记为 S（可同步事实）、D（派生结论）、R（本机注册）、O（操作日志）、A（审计链）、L（本机状态）、I（基础设施）、X（派生索引）之一。S、D、R 类固定带五列：`created_by`、`created_hlc`、`updated_by`（可空）、`updated_hlc`（可空）、`deleted`。O、A 类自带等价字段，L、I、X 类不参与同步、不随项目导出。ARC-009 的「每行记录」据此解释。契约 `RecordMeta` 增加可选字段 `updated_by`（同一 HLC 时按更新者客户端 ID 裁决需要它）。
2. **HLC 存储**：打包成非负 i64：`(wall_ms << 16) | counter`，wall_ms ≤ 2^47−1，counter ≤ 65535；计数用尽时向前借一毫秒；接收对端时间戳时校验范围并拒收超前 1 天以上者。比较键为 (HLC, 客户端 ID)，LWW 谓词用 SQLite 行值比较。契约里的 `Hlc` 结构不变，只增加 pack/unpack 与范围校验。
3. **取值时机与持久化**：每个写事务取一个 HLC，事务内所有行共用；每个库的 `sys_hlc_state` 持久化已发出的最大值，写事务开始时并入内存时钟、提交时写回，保证时钟回拨、进程重启与多进程写同一库时单调。
4. **客户端 ID**：权威来源只有 client.json（ADR-0010），库里只作为 TEXT 出现在 created_by / updated_by / client_id 等列，不记「本库属于谁」；同一库可被多个客户端 ID 写入。
5. **记录 ID**：项目、批次、笔记、操作、审计事件、任务用 UUIDv7；文档、出处、解析结果、块、提及、标签等事实用项目 ID 密钥的 HMAC 确定性 ID（出处在批内确定，使断点续导幂等）；别名、属性等派生表同样确定性。无自增整数作为任何引用，整数主键只有两处白名单：`aud_event.seq`（链序号）与 `sch_block_map.rid`（检索模块内部映射）。
6. **合并规则**：确定性 ID 的事实行冲突时保留较小的 (created_hlc, created_by)，内容字段必须一致，不一致按完整性错误告警；可变行按 (HLC, 客户端 ID) 的 LWW，墓碑与复活是普通更新；操作日志的 (client_id, seq) 唯一，且 seq 在**同一项目内**按客户端连续编号。
7. **引用完整性**：同步到达顺序不可控，S/D/R/O 类表不建外键；唯一允许的外键是同一模块内的 L 类表（如 job_item→job_task）。引用完整性靠应用层与 `doctor`。
8. **表名前缀 = 模块键**（aud_、prj_、ing_、prs_、ext_、ers_、grf_、nte_、sch_、qa_、nav_（导航）、cls_（分类）、rsk_（风险），infra 为 sys_、job_）。表、索引、触发器都带前缀；`cargo xtask arch` 增加规则：跨模块 SQL 引用、DDL 名称前缀、rusqlite 位置、`pub use store`、AUTOINCREMENT 与整数主键白名单、事务控制位置。模块目录化：`mod.rs` + 私有 `store/` + `migrations/`。跨模块写入 = 调用对方公开函数并传入同一个 `&mut Tx`。
9. **迁移**：每个模块、每个库文件各自一条版本线（版本从 1 连续）；迁移 SQL 嵌入程序；`sys_migration(module, version)` 记录校验和；已发布迁移不得修改；库版本高于程序则拒绝；有待迁移项且库内已有数据时先备份密文文件；每步一个事务、在写锁内复查、每步记一条审计事件；project.db 在首次打开该项目时迁移。DDL 使用 `STRICT` 等特性，要求所选 SQLCipher 基于 SQLite ≥ 3.37。
10. **项目身份**：项目属性、别名、标签、状态、默认标记以 global.db 的 `prj_registry` 等表为准，project.db 不存项目属性；「公司全称 + 项目名称」唯一性与「至多一个默认项目」由部分唯一索引保证；创建与删除为两阶段（`creating` / `deleting` 状态 + 启动恢复）；销毁记录不含名称，只含项目 ID、计数、清单摘要与可选的名称摘要；global.db 开启 `secure_delete`，销毁项目时清理 global.db 的迁移备份。共享项目的属性同步留到 M4（在 decision-op 里追加 kind，可追加、不破坏）。

## 后果

- 正面：元数据与 ID 规则在 M1 一次定死，M4 只需加协议与游标；表归属可由工具检查，ARC-005 不再靠自觉；迁移与审计、HLC 单调、崩溃恢复都有测试；S/D/R 类每行多约 58 字节（块表实测 +18.9%），换来 M4 不需要改表。
- 负面：打包 HLC 的 16 位计数与契约 u32 不一致，需要在 M4 协议里统一；自写迁移执行器要维护；每个模块要目录化并带 `TABLES` 登记与迁移文件；global.db 持有项目名称，需要 secure_delete 与备份清理；项目属性的跨设备同步尚未设计。
- 后续工作：contracts 小改并重新生成 Schema；`infra/db`、`modules/audit`、`modules/project` 先落地；xtask arch 补规则；更新 sync.md、log-events.md、crypto.md、specs/README.md 的措辞（随 M1 实现写入 docs/specs/storage.md）。
