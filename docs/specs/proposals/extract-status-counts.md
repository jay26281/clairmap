# 概览的提及计数

## 定案

为 `extract.status` 在项目库增加一条部分覆盖索引，键为 `(entity_type, example, partial, unbound)`，条件为 `deleted = 0`。计数查询指定这条索引，按类型顺序聚合，省掉提及表读取和临时排序。读法更新名单及流水线状态判断模型提及有没有规则来源替代时，关联子查询指定值索引，沿用新增计数索引前按类型与规范值查找的计划。[查询 SQL](../../../crates/clairmap-core/src/modules/extract/store/mention.rs)

沿用原有口径。统计 `ext_mention` 中 `deleted = 0` 的行，按类型计数并汇总三个标记。置信档、资料可见性和概览回执保持原样。实际注销资料后，概览计数已经与名单核对一致。注销后的墓碑与重抽、放回和模型补抽所提交的提及行由 SQLite 同步维护索引。

索引由旧库升级事务一次建成，与迁移记录和审计事件一同提交。断电或迁移失败由现有升级流程回滚、重试。恢复备份时，旧库照常迁移，正常的新版备份包含同一快照的表和索引。索引直接覆盖事实行，SQLite 对表和索引做同事务更新，因此无需自查或自修。最新版项目库缺少计数索引时，查询失败并提示“项目库缺了一个索引，请从备份恢复或重新导入”。

## 合并时调整迁移编号

小模型线先合入时，它占用抽取模块的 0004 至 0006。本线的 SQL 文件改名为 `0007_mention_status_counts.sql`，同步更新 `extract/mod.rs` 的版本常量和 `include_str!`。在 `infra/db/tests/upgrade.rs` 中同时更新本线冻结点和 `PINNED`，保留小模型线的冻结点，本线冻结点继承合并后的各模块版本。在 `upgrade/first_command.rs` 中保留小模型各形态自己的迁移门槛，再按是否达到 0007 区分缺少计数索引和已有计数索引，用 0006 的冻结点代表前者，0007 的冻结点代表当前形态，同时更新 `extract.status` 的首开起点。两线合并时另核对小模型的 `flags.review` 计数、查询计划和写入预算。

## 测量依据与备选

设计阶段，Linux 的 2,031 份旧项目副本有 74,919 条提及。原 SQL 读取 17,604 个 4 KiB 提及页（68.8 MiB），触发一次内存排序。关闭内存保护并预热后，现成 CLI 的七次 `extract.status` 中位为 640 ms。分离执行原 SQL 约 430–540 ms，页解密与 HMAC 约占其 CPU 时间一半。这些数字是实施前的定位结果。

| 方案 | 取舍 |
|---|---|
| 部分覆盖索引（采用） | 保留原快照与查询口径。额外空间和写入随生效提及数增长。迁移只有建索引，旧项目继续使用原有提及。 |
| 按资料存计数 | 设计原型读 13–20 ms，约占 0.48 MiB。每条事实写入需维护派生汇总，旧库须回填，并验证资料状态变动与并发下的计数。 |
| 按代次缓存概览计数 | 设计原型命中约 0.2 ms。事实变动后首次回填约 560 ms，模型连续发布时会反复失效，同时增加缓存发布和恢复状态。 |

`entity.stats` 分页扫描候选及有效支持。概览的无筛选 `finding.stats` 已使用派生计数，旧库未就绪时回退到覆盖索引聚合。

## 验证

- `EXPLAIN QUERY PLAN` 断言计数使用覆盖索引，无回表和临时排序，另核对索引的四个键列。用分散在两千块的两万条规则提及，以及集中在十个大块的两万条规则提及，断言关联子查询均走值索引。两组都含一百条规范值为空的模型提及。
- 每个旧版冻结起点升级到当前版，检查索引已随迁移提交。建索引后、提交前注入审计失败，重开验证这一步完整回滚及续跑。用已登记最新版却缺索引的项目核对报错。
- 用行业语料和 200 步随机操作在同一快照中比较新旧 SQL 的类型计数与三个标记。用 2,031 份项目比较相关查询的计划，并测量 `doc.reparse-changed` 和 `pipeline status` 七次调用的中位数。
- 实施阶段测过计数、整次 `extract.status`、库大小、首开升级时间与并发写入。接受每千条提及的插入耗时从 15.6 毫秒增至 19.4 毫秒。原并发写入减速预算为 5%，实施阶段的桌面轮询组达标，独立 CLI 压力组相对新版独占写入慢 7.4%。
- Windows 真窗口由验收在小模型后台补抽时连开 12 次概览，每次抽取卡片 2 秒内。

## 复核查询计划

用随产品构建的 SQLCipher（SQLite 3.54.1）打开含 2,031 份合成资料、74,919 条提及的项目库，在同一份数据上对照有无计数索引时的 `EXPLAIN QUERY PLAN`。命令使用正常的命令注册表入口，在 Linux 同进程预热后分别取七次中位数。流水线查询完整计算了 2,031 份资料的读法更新摘要。

| 查询 | 加索引前 | 第一轮改用块索引后 |
|---|---:|---:|
| `doc.reparse-changed` | 649.177 毫秒 | 602.015 毫秒 |
| `pipeline status` | 590.400 毫秒 | 589.584 毫秒 |

第一轮测量中，模型提及的规则来源查询在无计数索引时为 507.337 毫秒，新增计数索引但未固定块索引时为 31,501.225 毫秒，固定后为 483.062 毫秒。两个不同种子的随机项目各运行 200 步，每一步的同一快照内，新旧两种查询的类型计数与三个标记均相同。

| 评审所列查询 | 执行计划变化 |
|---|---|
| `mention::independent_credential` | 没变 |
| `mention::write_mention_partition` | 没变 |
| `mention::retire_model_column` | 没变 |
| `mention::retired_model_headers_since` | 没变 |
| `mention::retire_mentions` | 没变 |
| `mention::active_for_document` | 没变 |
| `mention::rule_hit_counts` | 没变 |
| `mention::rule_hit_rows` | 没变 |
| `mention::duplicate_model_hosts` | 没变 |
| `mention::column_score_rows` | 没变 |
| `mention::mention_by_id` | 没变 |
| `mention::mention_page`（无筛选） | 没变 |
| `mention::mention_page`（带筛选与游标） | 没变 |
| `mention::mention_detail_rows` | 没变 |
| `mention::same_span_candidates` | 没变 |
| `mention::children_of` | 没变 |
| `mention::TYPE_COUNTS` | 改用计数覆盖索引，16.772 → 6.056 毫秒 |
| `mention::TYPE_COUNTS_OF_DOCUMENT` | 没变 |
| `mention::FLAG_COUNTS` | 改用计数覆盖索引，638.708 → 10.919 毫秒 |
| `mention::FLAG_COUNTS_OF_DOCUMENT` | 没变 |
| `arbitration::mention_count` | 没变 |
| `arbitration::most_repeated_value` | 没变 |
| `arbitration::mention_blocks` | 没变 |
| `extract::navigation_entities` | 没变 |
| `dict::legacy_model_publication_paths` | 没变 |
| `dict::legacy_model_publications` | 没变 |
| `graph_read::evidence_location` | 没变 |
| `graph_read::evidence_at_block`（游标） | 没变 |
| `graph_read::evidence_at_block`（候选） | 没变 |
| `graph_read::has_mentions` | 没变 |
| `graph_read::rule_extractions_waiting` | 没变 |
| `graph_read::graph_mentions` | 没变 |
| `graph_read::same_text_mentions` | 没变 |
| `graph_read::graph_mention` | 没变 |
| `graph_read::risk_account_mentions` | 没变 |
| `graph_read::rule_inputs`（项目词典） | 没变 |
| `graph_read::rule_inputs`（全局词典） | 没变 |
| `graph_read::rule_inputs`（导入规则包） | 没变 |
| `graph_read::rule_inputs`（停用规则） | 没变 |
| `graph_read::document_has_mentions` | 没变 |
| `graph_read::block_mentions` | 没变 |
| `graph_read::evidence_mentions` | 没变 |
| `mention::changed_reading_model_sources` | 规则提及本来走值索引，加索引后误走计数索引，现指定原值索引 |
