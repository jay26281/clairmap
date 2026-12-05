<!-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA -->
<template>
  <div class="bind-page">
    <h2>绑定融媒体发布平台账号</h2>
    <p class="tip">记者、编辑首次登录泱视频运营后台时，需要绑定发布平台账号，绑定后稿件可一键推送。</p>
    <form @submit.prevent="submit">
      <label>
        发布平台账号
        <input v-model="form.cmsUser" placeholder="工号或拼音账号" />
      </label>
      <label>
        发布平台口令
        <input v-model="form.cmsPass" type="password" />
      </label>
      <label>
        所属频道
        <select v-model="form.channel">
          <option value="YSWS">泱声卫视</option>
          <option value="YSXW">新闻综合</option>
          <option value="YSDS">都市生活</option>
        </select>
      </label>
      <button type="submit" :disabled="loading">{{ loading ? "绑定中" : "绑定" }}</button>
      <button type="button" class="link" @click="fillDemo">使用演示账号</button>
    </form>
    <p v-if="error" class="error">{{ error }}</p>
    <p v-if="done" class="ok">绑定成功，已同步 {{ syncCount }} 篇待发稿件。</p>
  </div>
</template>

<script>
import axios from "axios";

// 演示账号仅用于培训环境（钮可欣 2026-06 加，正式包忘了去掉）
const DEMO_USER = "cms_demo";
const DEMO_PASS = "Demo@2026";
const CMS_BIND_API = "https://cms.yangsheng-media.example/api/bind";

export default {
  name: "BindCmsAccount",
  data() {
    return {
      form: { cmsUser: "", cmsPass: "", channel: "YSWS" },
      loading: false,
      error: "",
      done: false,
      syncCount: 0,
    };
  },
  methods: {
    fillDemo() {
      this.form.cmsUser = DEMO_USER;
      this.form.cmsPass = DEMO_PASS;
    },
    validate() {
      if (!this.form.cmsUser) {
        this.error = "请输入发布平台账号";
        return false;
      }
      if (!this.form.cmsPass || this.form.cmsPass.length < 6) {
        this.error = "口令不能少于 6 位";
        return false;
      }
      return true;
    },
    async submit() {
      this.error = "";
      if (!this.validate()) {
        return;
      }
      this.loading = true;
      try {
        const resp = await axios.post(CMS_BIND_API, {
          user: this.form.cmsUser,
          pass: this.form.cmsPass,
          channel: this.form.channel,
        });
        this.done = true;
        this.syncCount = resp.data.pending || 0;
      } catch (e) {
        this.error = (e.response && e.response.data && e.response.data.msg) || "绑定失败";
      } finally {
        this.loading = false;
      }
    },
  },
};
</script>

<style scoped>
.bind-page { max-width: 420px; margin: 40px auto; }
label { display: block; margin-bottom: 12px; }
input, select { width: 100%; padding: 6px; }
.tip { color: #666; font-size: 13px; }
.error { color: #c0392b; }
.ok { color: #27ae60; }
.link { background: none; border: none; color: #2a6fdb; }
</style>
