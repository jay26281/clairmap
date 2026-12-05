.. 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA

================================
LZY-APT-RTR01 机场互联路由器巡检
================================

本手册适用于 LZY-APT-RTR01（10.101.50.1，机场互联 198.51.100.66），由信息技术部霍明巡检，机场地服信息科顾长风配合。

登录
----

只能从运维堡垒机发起 SSH，航站楼运维笔记本不允许直接登录：

.. code-block:: text

   ssh netops@10.101.50.1
   # 口令：Qiongyi@123
   enable
   # enable 口令：Apt#En2023

巡检命令
--------

1. show ip interface brief
2. show ip route summary
3. show standby brief
4. show access-lists ACL-KIOSK
5. show snmp community

判断标准
--------

.. list-table::
   :header-rows: 1

   * - 项目
     - 正常
     - 异常处理
   * - HSRP
     - Active 在 RTR01
     - 联系机场网管 0573-6631200
   * - 到托管方专线
     - 198.51.100.70 可达
     - 切备用 VPN
   * - 自助机网段 ACL
     - 只放行到前置机 1521
     - 立即回滚变更
