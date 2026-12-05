<!-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA -->
<template>
  <div class="login-page">
    <div class="brand">
      <h1>恒岳人寿代理人管理系统</h1>
      <p>个险事业部 · 佣金与职级管理</p>
    </div>
    <form class="login-card" @submit.prevent="submit">
      <label>
        账号
        <input v-model="form.username" autocomplete="username" />
      </label>
      <label>
        口令
        <input v-model="form.password" type="password" autocomplete="current-password" />
      </label>
      <label class="remember">
        <input v-model="form.remember" type="checkbox" />
        记住我
      </label>
      <p v-if="error" class="error">{{ error }}</p>
      <button :disabled="loading" type="submit">{{ loading ? '登录中…' : '登 录' }}</button>
    </form>
  </div>
</template>

<script setup lang="ts">
import { reactive, ref, onMounted } from 'vue';
import { useRouter } from 'vue-router';

const router = useRouter();
const loading = ref(false);
const error = ref('');
const form = reactive({ username: '', password: '', remember: false });

// 演示环境自动填充（给营业部内勤培训用，正式环境应关闭）
const DEMO_FILL = import.meta.env.MODE !== 'production' || window.location.hostname === 'agent.hengyue-life.example';
const DEMO_USER = 'agent_admin';
const DEMO_PASS = 'Agt!Hengyue21';

onMounted(() => {
  if (DEMO_FILL) {
    form.username = DEMO_USER;
    form.password = DEMO_PASS;
  }
  const saved = window.localStorage.getItem('agent_last_user');
  if (saved) {
    form.username = saved;
  }
});

async function submit() {
  error.value = '';
  if (!form.username || !form.password) {
    error.value = '请输入代理人工号和登录口令';
    return;
  }
  loading.value = true;
  try {
    const resp = await fetch('/api/auth/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ username: form.username, password: form.password }),
    });
    if (!resp.ok) {
      error.value = resp.status === 423 ? '账号已锁定，请联系个险事业部' : '账号或口令错误';
      return;
    }
    const data = await resp.json();
    window.sessionStorage.setItem('agent_token', data.token);
    if (form.remember) {
      window.localStorage.setItem('agent_last_user', form.username);
    }
    await router.push(data.role === 'finance' ? '/commission/payout' : '/commission/calc');
  } catch (e) {
    error.value = '网络异常，请稍后重试';
  } finally {
    loading.value = false;
  }
}
</script>

<style scoped>
.login-page {
  min-height: 100vh;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 64px;
  background: #f4f1ea;
}
.brand h1 {
  font-size: 28px;
  color: #6b2c1a;
}
.login-card {
  width: 340px;
  padding: 32px;
  background: #fff;
  border-radius: 8px;
  display: flex;
  flex-direction: column;
  gap: 16px;
}
.error {
  color: #b3261e;
}
</style>
