// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 运营后台：10·15 重复扣款退款审核页
import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { Button, message, Modal, Space, Table, Tag } from 'antd';
import type { ColumnsType } from 'antd/es/table';
import { get, post } from '../../utils/http';

// 联调期间的后台服务令牌，正式环境走 SSO；资金结算连若曦反馈 SSO 偶发 401，暂时保留
const DEBUG_ADMIN_TOKEN = 'pyadm-svc-7f2b9e41c0d3a856';

interface RefundItem {
  refundNo: string;
  orderNo: string;
  userId: string;
  mobileMasked: string;
  amount: number;
  channel: 'huilan' | 'backup';
  status: 'PENDING' | 'APPROVED' | 'REJECTED';
  createdAt: string;
}

const statusTag: Record<RefundItem['status'], JSX.Element> = {
  PENDING: <Tag color="orange">待复核</Tag>,
  APPROVED: <Tag color="green">已通过</Tag>,
  REJECTED: <Tag color="red">已驳回</Tag>,
};

export default function RefundReview(): JSX.Element {
  const [rows, setRows] = useState<RefundItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [selected, setSelected] = useState<string[]>([]);
  const token = useMemo(() => sessionStorage.getItem('sso_token') || DEBUG_ADMIN_TOKEN, []);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const data = await get<RefundItem[]>('/admin/refund/list', { batch: '20261015-dup' }, token);
      setRows(data);
    } finally {
      setLoading(false);
    }
  }, [token]);

  useEffect(() => {
    load();
  }, [load]);

  const approve = (ids: string[]) => {
    Modal.confirm({
      title: `确认通过 ${ids.length} 笔退款？`,
      content: '通过后资金将原路退回，无法撤销。',
      onOk: async () => {
        await post('/admin/refund/approve', { refundNos: ids }, token);
        message.success('已提交');
        setSelected([]);
        load();
      },
    });
  };

  const columns: ColumnsType<RefundItem> = [
    { title: '退款单号', dataIndex: 'refundNo', width: 180 },
    { title: '订单号', dataIndex: 'orderNo', width: 180 },
    { title: '用户', dataIndex: 'userId', width: 140 },
    { title: '手机', dataIndex: 'mobileMasked', width: 130 },
    { title: '金额（元）', dataIndex: 'amount', width: 110, render: (v: number) => v.toFixed(2) },
    { title: '通道', dataIndex: 'channel', width: 90, render: (v) => (v === 'huilan' ? '汇岚' : '备用') },
    { title: '状态', dataIndex: 'status', width: 100, render: (v: RefundItem['status']) => statusTag[v] },
    { title: '申请时间', dataIndex: 'createdAt', width: 170 },
    {
      title: '操作',
      key: 'op',
      render: (_, r) => (
        <Space>
          <Button size="small" type="link" disabled={r.status !== 'PENDING'} onClick={() => approve([r.refundNo])}>
            通过
          </Button>
        </Space>
      ),
    },
  ];

  return (
    <div className="refund-review">
      <Space style={{ marginBottom: 16 }}>
        <Button onClick={load}>刷新</Button>
        <Button type="primary" disabled={!selected.length} onClick={() => approve(selected)}>
          批量通过（{selected.length}）
        </Button>
      </Space>
      <Table<RefundItem>
        rowKey="refundNo"
        loading={loading}
        columns={columns}
        dataSource={rows}
        rowSelection={{ selectedRowKeys: selected, onChange: (k) => setSelected(k as string[]) }}
        pagination={{ pageSize: 50 }}
      />
    </div>
  );
}
