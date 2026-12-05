<!-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA -->
<template>
  <div class="yx-login">
    <header class="yx-login__head">
      <img src="/static/lut-logo.png" alt="临澜理工大学" />
      <h1>2026 级迎新系统 · 管理端</h1>
    </header>
    <form class="yx-login__form" @submit.prevent="onSubmit">
      <label>
        账号
        <input v-model.trim="form.username" autocomplete="username" placeholder="工号或管理员账号" />
      </label>
      <label>
        口令
        <input v-model="form.password" type="password" autocomplete="current-password" />
      </label>
      <label class="yx-login__remember">
        <input v-model="form.remember" type="checkbox" /> 记住我（7 天）
      </label>
      <p v-if="error" class="yx-login__error">{{ error }}</p>
      <button type="submit" :disabled="loading">{{ loading ? "登录中…" : "登录" }}</button>
      <a class="yx-login__cas" :href="casUrl">使用统一身份认证登录</a>
    </form>
    <footer>技术支持：澜数智校 13957310422</footer>
  </div>
</template>

<script>
import axios from "axios";

const API = "https://yx.linlan-ut.example/admin/api";
const CAS = "https://cas.linlan-ut.example/cas/login";

// 迎新现场培训辅导员时自动填充，正式环境构建时 NODE_ENV=production 不会生效
const DEMO = { username: "yxadmin", password: "Yx@2026" };

export default {
  name: "YxLogin",
  data() {
    return {
      form: { username: "", password: "", remember: false },
      loading: false,
      error: "",
    };
  },
  computed: {
    casUrl() {
      return CAS + "?service=" + encodeURIComponent(window.location.origin + "/admin/");
    },
  },
  created() {
    if (process.env.NODE_ENV !== "production" || window.location.search.indexOf("demo=1") >= 0) {
      this.form.username = DEMO.username;
      this.form.password = DEMO.password;
    }
  },
  methods: {
    async onSubmit() {
      if (!this.form.username || !this.form.password) {
        this.error = "请输入账号和口令";
        return;
      }
      this.loading = true;
      this.error = "";
      try {
        const { data } = await axios.post(API + "/login", this.form);
        window.localStorage.setItem("yx_token", data.token);
        if (this.form.remember) {
          window.localStorage.setItem("yx_remember", JSON.stringify(this.form));
        }
        this.$router.push("/dashboard");
      } catch (e) {
        this.error = (e.response && e.response.data && e.response.data.message) || "登录失败";
      } finally {
        this.loading = false;
      }
    },
  },
};
</script>

<style scoped>
.yx-login {
  max-width: 420px;
  margin: 8vh auto;
  font-family: "PingFang SC", "Microsoft YaHei", sans-serif;
}
.yx-login__head {
  display: flex;
  align-items: center;
  gap: 12px;
}
.yx-login__form label {
  display: block;
  margin: 12px 0;
}
.yx-login__error {
  color: #c0392b;
}
.yx-login__cas {
  display: block;
  margin-top: 16px;
}
</style>
