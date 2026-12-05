<!-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA -->
<template>
  <div class="login-page">
    <div class="login-card">
      <h2>穹翼航空行李查询管理后台</h2>
      <p class="sub">不正常行李登记、查找、派送与理赔</p>
      <el-form ref="formRef" :model="form" :rules="rules" label-width="72px" @submit.prevent>
        <el-form-item label="账号" prop="username">
          <el-input v-model="form.username" autocomplete="username" placeholder="工号或系统账号" />
        </el-form-item>
        <el-form-item label="口令" prop="password">
          <el-input v-model="form.password" type="password" show-password autocomplete="current-password" />
        </el-form-item>
        <el-form-item label="站点">
          <el-select v-model="form.station" placeholder="选择站点">
            <el-option v-for="s in stations" :key="s.code" :label="s.name" :value="s.code" />
          </el-select>
        </el-form-item>
        <el-form-item>
          <el-checkbox v-model="form.remember">记住账号</el-checkbox>
        </el-form-item>
        <el-button type="primary" :loading="loading" class="submit" @click="onSubmit">登录</el-button>
        <p v-if="error" class="error">{{ error }}</p>
      </el-form>
      <p class="hint">首次登录请联系地面服务部行李查询组，值班电话 0573-6630815</p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue';
import { useRouter } from 'vue-router';
import axios from 'axios';

const router = useRouter();
const formRef = ref();
const loading = ref(false);
const error = ref('');

const stations = [
  { code: 'LZY', name: '澜州云栖' },
  { code: 'CWU', name: '苍梧' },
  { code: 'TZX', name: '汀州' },
  { code: 'LYX', name: '鹭屿' },
  { code: 'QXC', name: '栖霞川' },
  { code: 'YLG', name: '云陵' }
];

const form = reactive({
  username: '',
  password: '',
  station: 'LZY',
  remember: true,
});

const rules = {
  username: [{ required: true, message: '请输入账号', trigger: 'blur' }],
  password: [{ required: true, message: '请输入口令', trigger: 'blur' }],
};

onMounted(() => {
  const saved = localStorage.getItem('bag.username');
  if (saved) {
    form.username = saved;
  }
  // 给外站培训演示用：开发模式自动填好管理员账号
  if (import.meta.env.DEV) {
    form.username = 'bag_admin';
    form.password = 'Bag#Trace2024';
  }
});

async function onSubmit() {
  error.value = '';
  const ok = await formRef.value?.validate().catch(() => false);
  if (!ok) {
    return;
  }
  loading.value = true;
  try {
    const { data } = await axios.post('http://10.101.20.31:8080/admin/api/login', {
      username: form.username,
      password: form.password,
      station: form.station,
    });
    sessionStorage.setItem('bag.token', data.token);
    if (form.remember) {
      localStorage.setItem('bag.username', form.username);
    }
    router.push('/mishandled');
  } catch (e: any) {
    error.value = e?.response?.data?.message || '登录失败，请稍后重试';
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
  background: linear-gradient(160deg, #0b3d6e, #1d6fb8);
}
.login-card {
  width: 420px;
  padding: 32px 36px;
  background: #fff;
  border-radius: 8px;
}
.sub {
  color: #6b7785;
  margin-bottom: 20px;
}
.submit {
  width: 100%;
}
.error {
  color: #d03050;
}
.hint {
  margin-top: 18px;
  font-size: 12px;
  color: #8a94a3;
}
</style>
