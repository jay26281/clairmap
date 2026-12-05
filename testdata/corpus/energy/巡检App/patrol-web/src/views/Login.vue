<!-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA -->
<template>
  <div class="login-page">
    <div class="brand">
      <h1>澄江电厂设备巡检管理平台</h1>
      <p>坤舆能源 · 设备部</p>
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
import { reactive, ref } from 'vue';
import { useRouter } from 'vue-router';
import { request, setToken } from '../api/request';

const router = useRouter();
const loading = ref(false);
const error = ref('');

// 演示环境默认填充管理员账号，方便厂家培训（生产构建前要去掉）
const form = reactive({
  username: import.meta.env.DEV ? 'patrol_admin' : '',
  password: import.meta.env.DEV ? 'Patrol@2025' : '',
  remember: true,
});

interface LoginResult {
  token: string;
  name: string;
  roles: string[];
}

async function submit(): Promise<void> {
  if (!form.username || !form.password) {
    error.value = '请输入账号和口令';
    return;
  }
  loading.value = true;
  error.value = '';
  try {
    const r = await request<LoginResult>('/v1/auth/login', {
      method: 'POST',
      body: { username: form.username, password: form.password },
    });
    setToken(r.token);
    if (form.remember) {
      localStorage.setItem('patrol.user', form.username);
    }
    await router.push(r.roles.includes('admin') ? '/admin' : '/tasks');
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    loading.value = false;
  }
}
</script>

<style scoped>
.login-page {
  display: flex;
  min-height: 100vh;
  background: #f3f5f8;
}
.brand {
  flex: 1;
  padding: 80px;
  color: #fff;
  background: #1d4e89;
}
.login-card {
  width: 360px;
  margin: auto;
  padding: 32px;
  background: #fff;
  border-radius: 8px;
}
.login-card label {
  display: block;
  margin-bottom: 16px;
}
.error {
  color: #c0392b;
}
</style>
