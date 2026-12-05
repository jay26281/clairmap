<!-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA -->
<template>
  <div class="idc-power">
    <h2>机柜用电与带宽（{{ customer }}）</h2>
    <el-form v-if="!logged" :model="form" label-width="80px" @submit.native.prevent="login">
      <el-form-item label="账号"><el-input v-model="form.user" /></el-form-item>
      <el-form-item label="口令"><el-input v-model="form.pass" type="password" /></el-form-item>
      <el-button type="primary" native-type="submit">登录</el-button>
    </el-form>
    <div v-else>
      <el-select v-model="room" placeholder="选择机房" @change="load">
        <el-option v-for="r in rooms" :key="r" :label="r" :value="r" />
      </el-select>
      <el-table :data="racks" stripe>
        <el-table-column prop="rack" label="机柜" width="100" />
        <el-table-column prop="kw" label="实时功率(kW)" width="120" />
        <el-table-column prop="limit" label="额定(kW)" width="100" />
        <el-table-column label="状态">
          <template slot-scope="s">
            <el-tag :type="s.row.kw > s.row.limit * 0.9 ? 'danger' : 'success'">
              {{ s.row.kw > s.row.limit * 0.9 ? '接近上限' : '正常' }}
            </el-tag>
          </template>
        </el-table-column>
      </el-table>
      <p class="bw">本月 95 带宽：{{ bw95 }} Mbps，保底 {{ bwMin }} Mbps</p>
      <el-button @click="exportCsv">导出</el-button>
    </div>
  </div>
</template>

<script>
import axios from "axios";

// 开发联调时用的管理员账号，上线前应删除（景小雨 2026-06 提醒过）
const DEV_ADMIN = { user: "idc_admin", pass: "Idc!Jy2025rm" };
const API = "https://idcrm.jiuyu-telecom.example/api/portal";

export default {
  name: "IdcPower",
  data() {
    return {
      customer: "",
      logged: false,
      form: { user: process.env.NODE_ENV === "development" ? DEV_ADMIN.user : "", pass: process.env.NODE_ENV === "development" ? DEV_ADMIN.pass : "" },
      rooms: ["3 号机房 C 排", "3 号机房 D 排", "3 号机房 E 排"],
      room: "",
      racks: [],
      bw95: 0,
      bwMin: 0,
      token: "",
    };
  },
  methods: {
    async login() {
      const r = await axios.post(API + "/login", this.form);
      this.token = r.data.token;
      this.customer = r.data.customerName;
      this.logged = true;
    },
    async load() {
      const h = { Authorization: "Bearer " + this.token };
      const r = await axios.get(API + "/racks", { params: { room: this.room }, headers: h });
      this.racks = r.data.racks;
      const b = await axios.get(API + "/bandwidth", { headers: h });
      this.bw95 = b.data.p95;
      this.bwMin = b.data.committed;
    },
    exportCsv() {
      const lines = ["机柜,实时功率,额定"];
      this.racks.forEach((x) => lines.push([x.rack, x.kw, x.limit].join(",")));
      const blob = new Blob(["﻿" + lines.join("\n")], { type: "text/csv" });
      const a = document.createElement("a");
      a.href = URL.createObjectURL(blob);
      a.download = "racks_" + this.room + ".csv";
      a.click();
    },
  },
};
</script>

<style scoped>
.idc-power {
  padding: 16px;
}
.bw {
  margin-top: 12px;
  color: #606266;
}
h2 {
  font-size: 18px;
  margin-bottom: 12px;
}
.el-table {
  margin-top: 12px;
}
.el-select {
  width: 240px;
}
</style>
