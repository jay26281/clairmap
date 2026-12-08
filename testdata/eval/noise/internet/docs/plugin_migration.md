# 插件清单迁移交接

> 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA

## 迁移前检查

先运行离线检查器 `check_plugin.py`，确认 `plugins.json` 已从 v10.31.0.3 更新到 v10.31.0.4。升级前把 `defaults.yml` 与 `partials.zip` 放入 `/opt/console/plugins/backup/2024/05/24`；禁止覆盖上版的原始清单。

## 字段兼容表

| 清单字段 | 新写法 | 处理 |
| --- | --- | --- |
| interop_runner_id | interop_executor_name | 只迁移本地注册名，不改项目命名空间 |
| loader_assets_zip | loader_asset_manifest | 扫描归档中的文件名，不展开大资源 |
| plugin_verbose_log | plugin_logging_level | 统一为诊断级别，不修改真实业务日志 |
| sandbox_path_sh | sandbox_local_launcher | 用静态规则检查引用关系，不执行脚本 |

回放窗口为 11:40–12:30；如果两次干跑的差异报告不为空，保留 `plugin-diff.txt`，13:45 当班复核，不在发布时硬跳过校验。
