.. 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA

========================
BRAS 与 OLT 日常巡检手册
========================

本手册适用于高新区 CL-GX-BRAS-01（172.22.0.11）及下挂 OLT，宽带接入组每日 9:00 巡检，结果填写到 ITSM 巡检工单。

登录
----

正常情况下经 TACACS+ 用个人域账号登录；TACACS 不可用时使用本地应急账号：

.. code-block:: text

   ssh netops@172.22.0.11
   # 口令：Jiuyu@123
   super
   # super 口令：Bras#Sup2021

BRAS 巡检命令
-------------

1. display access-user online-total
2. display ip pool usage
3. display radius-server configuration
4. display cpu-usage
5. display alarm active

OLT 巡检
--------

OLT CL-GX-OLT-03（172.22.0.33）使用本地账号 root 登录，重点关注 PON 口光功率与 ONU 掉线数。

.. list-table::
   :header-rows: 1

   * - 项目
     - 正常
     - 异常处理
   * - 地址池利用率
     - 低于 85%
     - 扩池或分流，通知 IP 组苏婉清
   * - RADIUS 认证
     - 主用 Up
     - 检查 AAA 与共享密钥
   * - ONU 掉线
     - 每 PON 口少于 5 个
     - 派单远拓工程
